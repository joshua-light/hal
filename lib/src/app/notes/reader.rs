//! Navigation uses Markdown source offsets, not transient wrapped row numbers.
//! Only explicit picker selections can launch a URL. Titles are resolved at
//! navigation time so adding a page can resolve a previously dangling link.
use super::{Library, Notes, Prompt};
use crate::app::Tab;
use crate::markdown::Link;
use std::{collections::HashSet, io};

#[derive(Clone)]
pub(super) enum Action {
    Jump(usize, usize),
    External(String),
    Card(String),
    Unresolved(String),
    Toggle(usize),
    Fold(usize),
}

#[derive(Default)]
pub(crate) struct Reader {
    pub offsets: Vec<usize>,
    pub rows: Vec<ratatui::text::Line<'static>>,
    pub width: usize,
    pub theme: usize,
    pub boxes: Vec<(usize, usize, usize)>,
    pub folded: HashSet<usize>,
    pub target: Option<usize>,
    pub(super) external: Option<String>,
    pub(super) card: Option<String>,
    back: Vec<(String, usize)>,
    forward: Vec<(String, usize)>,
}
impl Reader {
    pub(super) fn reset(&mut self) {
        self.rows.clear();
        self.boxes.clear();
        self.offsets.clear();
        self.folded.clear();
        self.target = None;
    }
}

impl Library {
    fn resolve(&self, source: usize, link: &Link) -> Action {
        let target = link.target.trim();
        // Windows opens external targets via cmd start. Don't pass command
        // metacharacters from an untrusted Markdown document to a shell.
        let shell_meta = cfg!(windows) && target.contains(['&', '|', '^', '%', '!', '(', ')']);
        if !link.wiki
            && !shell_meta
            && (target.starts_with("https://") || target.starts_with("http://"))
            && !target
                .chars()
                .any(|c| c.is_control() || matches!(c, '"' | '<' | '>' | '`'))
        {
            return Action::External(target.to_string());
        }
        let (name, fragment) = target.split_once('#').unwrap_or((target, ""));
        let name = name.trim().trim_start_matches("./");
        let name = name.strip_suffix(".md").unwrap_or(name);
        let dest = if name.is_empty() {
            Some(source)
        } else {
            self.index(name).or_else(|| {
                let title = name.replace("%20", " ").to_lowercase();
                let mut hits = self
                    .pages
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| !p.archived && p.title.to_lowercase() == title);
                let (id, _) = hits.next()?;
                hits.next().is_none().then_some(id)
            })
        };
        if let Some(i) = dest.filter(|&i| !self.pages[i].archived) {
            if fragment.is_empty() {
                return Action::Jump(i, 0);
            }
            if let Some(at) = self.indexes[i].anchor(fragment) {
                return Action::Jump(i, at);
            }
        }
        Action::Unresolved(target.into())
    }
}

impl Notes {
    pub(super) fn choices(&self, kind: Prompt) -> Vec<(Action, String)> {
        let i = self.selected;
        let lib = &self.library;
        let mut rows = Vec::new();
        let Some(index) = lib.indexes.get(i) else {
            return rows;
        };
        match kind {
            Prompt::Contents | Prompt::Sections => {
                for h in &index.headings {
                    let marker = if self.reader.folded.contains(&h.at) {
                        "▸"
                    } else {
                        "▾"
                    };
                    let action = if kind == Prompt::Sections {
                        Action::Fold(h.at)
                    } else {
                        Action::Jump(i, h.at)
                    };
                    rows.push((
                        action,
                        format!("{}{marker} {}", "  ".repeat(h.level - 1), h.title),
                    ));
                }
                if kind == Prompt::Contents {
                    for (label, at) in &index.footnotes {
                        rows.push((Action::Jump(i, *at), format!("[{label}] Footnote")));
                    }
                }
            }
            Prompt::Checklist => {
                for &at in &index.tasks {
                    let line = lib.bodies[i][at..].lines().next().unwrap_or_default();
                    rows.push((Action::Toggle(at), line.into()));
                }
            }
            Prompt::Tags => {
                for (j, doc) in lib
                    .indexes
                    .iter()
                    .enumerate()
                    .filter(|(j, _)| !lib.pages[*j].archived)
                {
                    for tag in &doc.tags {
                        rows.push((Action::Jump(j, 0), format!("{tag}  ·  {}", lib.path(j))));
                    }
                }
                rows.sort_by(|a, b| a.1.cmp(&b.1));
            }
            Prompt::Links => {
                for link in &index.links {
                    let dest = lib.resolve(i, link);
                    let label = match &dest {
                        Action::Jump(j, _) => {
                            let frag = link
                                .target
                                .split_once('#')
                                .map_or(String::new(), |(_, h)| format!("  #{}", h));
                            format!("→ {}  {}{frag}", lib.pages[*j].icon, lib.path(*j))
                        }
                        Action::External(url) => format!("↗ {url}"),
                        _ => format!("? {}", link.target),
                    };
                    rows.push((dest, label));
                }
                for link in &index.cards {
                    let icon = Tab::Tasks.icon();
                    rows.push(match self.cards.get(&link.id) {
                        Some(card) => (
                            Action::Card(link.id.clone()),
                            format!("→ {icon}  {}  ·  {}", card.name, card.status.board_label()),
                        ),
                        None => (
                            Action::Unresolved(link.name.clone()),
                            format!("? {icon}  {}  ·  not on this board", link.name),
                        ),
                    });
                }
                for (j, doc) in lib.indexes.iter().enumerate() {
                    if i == j || lib.pages[j].archived {
                        continue;
                    }
                    if doc
                        .links
                        .iter()
                        .any(|l| matches!(lib.resolve(j,l),Action::Jump(k,_) if k==i))
                    {
                        rows.push((
                            Action::Jump(j, 0),
                            format!("← {}  {}", lib.pages[j].icon, lib.path(j)),
                        ));
                    }
                }
            }
            _ => {}
        }
        rows
    }
    fn location(&self) -> (String, usize) {
        (
            self.library.pages[self.selected].id.clone(),
            self.reader
                .target
                .unwrap_or_else(|| self.reader.offsets.get(self.scroll).copied().unwrap_or(0)),
        )
    }
    pub(super) fn history(&mut self, forward: bool) {
        let current = self.location();
        let r = &mut self.reader;
        let (from, to) = if forward {
            (&mut r.forward, &mut r.back)
        } else {
            (&mut r.back, &mut r.forward)
        };
        while let Some((id, at)) = from.pop() {
            if let Some(i) = self
                .library
                .index(&id)
                .filter(|&i| !self.library.pages[i].archived)
            {
                to.push(current);
                self.reveal(i);
                self.reader.target = Some(at);
                break;
            }
        }
    }
    pub(super) fn follow(&mut self, action: Action) -> io::Result<()> {
        let i = self.selected;
        match action {
            Action::Card(id) => self.reader.card = Some(id),
            Action::External(url) => self.reader.external = Some(url),
            Action::Unresolved(s) => {
                return Err(io::Error::other(format!(
                    "missing or ambiguous destination: {s}"
                )))
            }
            Action::Jump(j, at) => {
                self.reader.back.push(self.location());
                self.reader.forward.clear();
                self.reveal(j);
                self.reader.target = Some(at);
            }
            Action::Fold(at) => {
                if !self.reader.folded.remove(&at) {
                    self.reader.folded.insert(at);
                }
                self.reveal_section(at);
            }
            Action::Toggle(at) => {
                let mut body = self.library.bodies[i].clone();
                let mark = match body.get(at..at + 3) {
                    Some("[ ]") => "[x]",
                    Some("[x]" | "[X]") => "[ ]",
                    _ => return Err(io::Error::other("checkbox changed; reload first")),
                };
                body.replace_range(at..at + 3, mark);
                self.library.write(i, &body)?;
                self.reveal_section(at);
            }
        }
        Ok(())
    }
    fn reveal_section(&mut self, at: usize) {
        for h in &self.library.indexes[self.selected].headings {
            if h.at < at && at < h.end {
                self.reader.folded.remove(&h.at);
            }
        }
        self.reader.rows.clear();
        self.reader.target = Some(at);
    }
}
