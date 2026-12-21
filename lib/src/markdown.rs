//! Common Markdown dialect and source locations. Indexes and the terminal
//! renderer use the same parser, never pattern-match links inside code.
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use std::ops::Range;

pub(crate) fn events(source: &str) -> impl Iterator<Item = (Event<'_>, Range<usize>)> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_GFM
        | Options::ENABLE_WIKILINKS;
    Parser::new_ext(source, options).into_offset_iter()
}

/// GFM-style bare web addresses outside inline links and code spans.
pub(crate) fn urls(text: &str) -> impl Iterator<Item = linkify::Link<'_>> {
    let mut finder = linkify::LinkFinder::new();
    finder
        .kinds(&[linkify::LinkKind::Url])
        .url_must_have_scheme(false);
    finder.links(text).filter(|l| {
        ["https://", "http://", "www."]
            .iter()
            .any(|p| l.as_str().starts_with(p))
    })
}

/// In live edit mode, keep a whole table/list/fence editable rather than
/// trying to split structural Markdown in the middle of a block.
pub(crate) fn active_block(text: &str, cursor: usize) -> Range<usize> {
    let start = text[..cursor].rfind('\n').map_or(0, |i| i + 1);
    let end = text[cursor..].find('\n').map_or(text.len(), |n| cursor + n);
    for (event, r) in events(text) {
        if r.start > end {
            break;
        }
        if matches!(event, Event::Start(_) | Event::Rule) && r.start <= end && r.end > start {
            return start.min(r.start)..end.max(r.end);
        }
    }
    start..end
}

#[derive(Debug)]
pub(crate) struct Heading {
    pub title: String,
    pub level: usize,
    pub at: usize,
    pub end: usize,
}

#[derive(Debug)]
pub(crate) struct Link {
    pub target: String,
    pub wiki: bool,
}

/// `[name](#tk-…)`. The name is the one the card had when it was linked: all
/// there is to show on a machine whose board lacks the card.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CardLink {
    pub id: String,
    pub name: String,
}

#[derive(Default, Debug)]
pub(crate) struct Index {
    pub headings: Vec<Heading>,
    pub links: Vec<Link>,
    pub tasks: Vec<usize>,
    pub tags: Vec<String>,
    pub cards: Vec<CardLink>,
    pub footnotes: Vec<(String, usize)>,
}

fn on_boundary(text: &str, at: usize) -> bool {
    text[..at]
        .chars()
        .next_back()
        .is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '[' | ','))
}
fn in_hashtag(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | '/')
}

/// An inline link whose label reads as plain text, whatever it contains.
pub(crate) fn inline_link(label: &str, target: &str) -> String {
    let mut link = String::from("[");
    for c in label.chars() {
        if matches!(c, '\\' | '[' | ']' | '`' | '<') {
            link.push('\\');
        }
        link.push(c);
    }
    link + "](" + target + ")"
}

/// The board card a link leads to: `#tk-` and the digits the board mints.
pub(crate) fn card_id(target: &str) -> Option<&str> {
    let id = target.strip_prefix('#')?;
    let digits = id.strip_prefix("tk-")?;
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

/// The hashtag being typed up to `cursor`, a lone `#` included. Code has none.
pub(crate) fn hashtag_before(text: &str, cursor: usize) -> Option<Range<usize>> {
    let start = text[..cursor].trim_end_matches(in_hashtag).len();
    let at = start
        .checked_sub(1)
        .filter(|&i| text[i..].starts_with('#'))?;
    let in_code = || {
        events(text).any(|(event, r)| {
            matches!(event, Event::Start(Tag::CodeBlock(_)) | Event::Code(_))
                && r.start <= at
                && at < r.end
        })
    };
    (on_boundary(text, at) && !in_code()).then_some(at..cursor)
}

/// Hashtags start on a word boundary, not inside URLs, identifiers or escapes.
pub(crate) fn tags(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    text.match_indices('#').filter_map(|(i, _)| {
        if !on_boundary(text, i) {
            return None;
        }
        let tail = &text[i + 1..];
        if !tail.starts_with(char::is_alphabetic) {
            return None;
        }
        let len = tail.find(|c| !in_hashtag(c)).unwrap_or(tail.len());
        Some(i..i + 1 + len)
    })
}

impl Index {
    pub fn parse(text: &str) -> Self {
        let mut index = Self::default();
        let mut heading = None;
        let mut code = false;
        let mut link_depth = 0;
        let mut card: Option<CardLink> = None;
        let mut open: Vec<usize> = Vec::new();
        for (event, range) in events(text) {
            match event {
                Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock) => code = true,
                Event::End(TagEnd::CodeBlock | TagEnd::HtmlBlock) => code = false,
                Event::Start(Tag::Heading { level, .. }) => {
                    let level = level as usize;
                    while open
                        .last()
                        .is_some_and(|&i| index.headings[i].level >= level)
                    {
                        index.headings[open.pop().unwrap()].end = range.start;
                    }
                    open.push(index.headings.len());
                    heading = Some(Heading {
                        title: String::new(),
                        level,
                        at: range.start,
                        end: text.len(),
                    });
                }
                Event::End(TagEnd::Heading(_)) => {
                    if let Some(h) = heading.take() {
                        index.headings.push(h)
                    }
                }
                Event::Start(Tag::Link { dest_url, .. }) if card_id(&dest_url).is_some() => {
                    link_depth += 1;
                    card = card_id(&dest_url).map(|id| CardLink {
                        id: id.to_string(),
                        name: String::new(),
                    });
                }
                Event::Start(
                    Tag::Link {
                        dest_url,
                        link_type,
                        ..
                    }
                    | Tag::Image {
                        dest_url,
                        link_type,
                        ..
                    },
                ) => {
                    link_depth += 1;
                    index.links.push(Link {
                        target: dest_url.to_string(),
                        wiki: matches!(link_type, LinkType::WikiLink { .. }),
                    });
                }
                Event::End(end @ (TagEnd::Link | TagEnd::Image)) => {
                    link_depth -= 1;
                    if let Some(c) = card.take_if(|_| end == TagEnd::Link) {
                        if !index.cards.iter().any(|seen| seen.id == c.id) {
                            index.cards.push(c);
                        }
                    }
                }
                Event::Start(Tag::FootnoteDefinition(name)) => {
                    index.footnotes.push((name.to_string(), range.start))
                }
                Event::TaskListMarker(_) => index.tasks.push(range.start),
                Event::Text(s) if !code => {
                    if let Some(h) = &mut heading {
                        h.title.push_str(&s);
                    }
                    if let Some(c) = &mut card {
                        c.name.push_str(&s);
                    }
                    if link_depth == 0 {
                        index.links.extend(urls(&s).map(|url| {
                            let u = url.as_str();
                            Link {
                                target: if u.starts_with("www.") {
                                    format!("https://{u}")
                                } else {
                                    u.into()
                                },
                                wiki: false,
                            }
                        }));
                    }
                    if link_depth == 0 && text[range.clone()] == *s {
                        for tag in tags(&s) {
                            if tag.start == 0 && text[..range.start].ends_with('\\') {
                                continue;
                            }
                            let tag = s[tag].to_lowercase();
                            if !index.tags.contains(&tag) {
                                index.tags.push(tag);
                            }
                        }
                    }
                }
                Event::Code(s) => {
                    if let Some(h) = &mut heading {
                        h.title.push_str(&s);
                    }
                    if let Some(c) = &mut card {
                        c.name.push_str(&s);
                    }
                }
                _ => {}
            }
        }
        index
    }
    pub fn anchor(&self, fragment: &str) -> Option<usize> {
        let name = fragment.trim().replace("%20", " ").to_lowercase();
        self.headings
            .iter()
            .find(|h| {
                let title = h.title.trim().to_lowercase();
                let slug: String = title
                    .chars()
                    .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' '))
                    .collect();
                title == name || slug.replace(' ', "-") == name
            })
            .map(|h| h.at)
            .or_else(|| {
                self.footnotes
                    .iter()
                    .find(|(label, _)| label.to_lowercase() == name)
                    .map(|(_, at)| *at)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn index_uses_semantic_nodes_not_examples_or_escapes() {
        let md="# A **heading**\n\n[[Another page#Title|alias]] and [B](id.md) #Rust #世界\n\n- [ ] unfinished\n\n`#ignore` \\#ignored\n\n```md\n[[Code]] #not-a-tag\n- [ ] noop\n```\n\n## Child\n\n# Next";
        let doc = Index::parse(md);
        assert_eq!(doc.headings[0].title, "A heading");
        assert_eq!(doc.headings[0].end, md.rfind("# Next").unwrap());
        assert_eq!(doc.anchor("a-heading"), Some(0));
        assert_eq!(doc.tags, ["#rust", "#世界"]);
        assert_eq!(doc.links.len(), 2);
        assert!(doc.links[0].wiki);
        assert_eq!(doc.links[0].target, "Another page#Title");
        assert_eq!(doc.tasks, [md.find("[ ]").unwrap()]);
    }
    #[test]
    fn card_links_keep_the_name_they_were_given() {
        let name = r"Fix [bots] `a\b` <T> #now";
        let link = inline_link(name, "#tk-12");
        let doc = Index::parse(&format!("# On {link}\n\n{link} [local](#on) `[x](#tk-4)`"));
        let card = CardLink {
            id: "tk-12".into(),
            name: name.into(),
        };
        assert_eq!(doc.cards, [card]);
        assert_eq!(doc.headings[0].title, format!("On {name}"));
        assert_eq!(doc.links.len(), 1);
        assert!(doc.tags.is_empty());
    }
    #[test]
    fn a_hashtag_is_typed_on_a_word_boundary_outside_code() {
        let typed = |text: &str| hashtag_before(text, text.len()).map(|r| text[r].to_string());
        assert_eq!(typed("see #fix-bo").as_deref(), Some("#fix-bo"));
        assert_eq!(typed("(#").as_deref(), Some("#"));
        for text in ["", "word", "# ", "##", "a#b", "```\n#inc"] {
            assert_eq!(typed(text), None, "{text}");
        }
    }
}
