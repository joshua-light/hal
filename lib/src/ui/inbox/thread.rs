//! An item's conversation, drawn for reading: who said what, and what to
//! answer.
//!
//! Each comment is a block under a bar in its writer's colour: yours in
//! the accent, an agent's blue, a person's gray. The newest comment is the
//! one to act on, so it alone is at full strength, under a `newest` rule;
//! the ones before it are dimmed, and those between the first and the
//! newest are cut to a few lines. A question's numbered options become key
//! chips, the key that picks each one.

use crate::inbox::{Comment, Item};
use crate::ui::common::{age, Dot};
use crate::ui::palette::{accent_fg, separator_fg, DIM_TEXT, LABEL_GRAY, MUTED_TEXT};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

/// Lines a comment between the first and the newest keeps.
const MIDDLE_LINES: usize = 6;
/// The left bar and its gap.
const GUTTER: usize = 2;
/// The words an agent marks its own pick with, inside an option.
const PICK_MARK: &str = "(my pick)";

/// The item's page body: its thread when it has one, else its Markdown.
pub(super) fn lines(item: &Item, width: usize, now: i64) -> Vec<Line<'static>> {
    if item.comments.is_empty() {
        return crate::ui::markdown::render(&item.body, width);
    }
    let last = item.comments.len() - 1;
    let mut out = Vec::new();
    for (i, comment) in item.comments.iter().enumerate() {
        let place = match i {
            _ if i == last => Place::Newest,
            0 => Place::First,
            _ => Place::Middle,
        };
        if place == Place::Newest && last > 0 {
            out.push(newest_rule(width));
        }
        out.push(header(comment, now));
        let text_width = width.saturating_sub(GUTTER).max(8);
        let mut body = match place == Place::Newest && item.picks > 0 && comment.agent {
            true => question(&comment.text, text_width),
            false => crate::ui::markdown::render(&comment.text, text_width),
        };
        if place == Place::Middle && body.len() > MIDDLE_LINES {
            let cut = body.len() - MIDDLE_LINES;
            body.truncate(MIDDLE_LINES);
            body.push(Line::from(Span::styled(
                format!("… {cut} more lines"),
                Style::default().fg(MUTED_TEXT),
            )));
        }
        let bar = Span::styled("▎ ", Style::default().fg(colour(comment)));
        for line in body {
            let line = match place {
                Place::Newest => line,
                _ => faded(line),
            };
            let mut spans = vec![bar.clone()];
            spans.extend(line.spans);
            out.push(Line::from(spans));
        }
        out.push(Line::default());
    }
    out.pop();
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    First,
    Middle,
    Newest,
}

/// The writer's colour: yours, an agent's, or a person's.
fn colour(comment: &Comment) -> Color {
    match (comment.mine, comment.agent) {
        (true, _) => accent_fg(),
        (false, true) => Dot::Asking.steady(),
        (false, false) => LABEL_GRAY,
    }
}

/// `▎ Name · Minor · 85% · 2h`
fn header(comment: &Comment, now: i64) -> Line<'static> {
    let colour = colour(comment);
    let name = match comment.mine {
        true => colour,
        false if comment.agent => colour,
        false => Color::White,
    };
    let mut spans = vec![
        Span::styled("▎ ", Style::default().fg(colour)),
        Span::styled(
            comment.who.clone(),
            Style::default().fg(name).add_modifier(Modifier::BOLD),
        ),
    ];
    let facts = [
        comment.tag.clone(),
        comment.at.map(|at| format!("{} ago", age(now, at))),
    ];
    for fact in facts.into_iter().flatten() {
        spans.push(Span::styled(
            format!(" · {fact}"),
            Style::default().fg(MUTED_TEXT),
        ));
    }
    Line::from(spans)
}

/// `── newest ──────…`: where the part to act on starts.
fn newest_rule(width: usize) -> Line<'static> {
    let label = " newest ";
    let rest = width.saturating_sub(2 + label.chars().count());
    Line::from(vec![
        Span::styled("──", Style::default().fg(separator_fg())),
        Span::styled(
            label,
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("─".repeat(rest), Style::default().fg(separator_fg())),
    ])
}

/// A line of an earlier comment: there to remind, not to read first.
fn faded(line: Line<'static>) -> Line<'static> {
    let spans = line
        .spans
        .into_iter()
        .map(|s| {
            let style = s.style.fg(DIM_TEXT).remove_modifier(Modifier::BOLD);
            Span::styled(s.content, style)
        })
        .collect::<Vec<_>>();
    Line::from(spans)
}

/// A question's text: prose as Markdown, each `N. option` as a key chip
/// and its text, the agent's own pick marked.
fn question(text: &str, width: usize) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let mut prose = String::new();
    for raw in text.lines() {
        match option(raw) {
            Some((n, said)) => {
                out.extend(crate::ui::markdown::render(&prose, width));
                prose.clear();
                out.extend(option_lines(n, said, width));
            }
            None => {
                prose.push_str(raw);
                prose.push('\n');
            }
        }
    }
    out.extend(crate::ui::markdown::render(&prose, width));
    out
}

/// `3. Leave as is.` as its number and its text.
fn option(line: &str) -> Option<(char, &str)> {
    let line = line.trim_start();
    let mut chars = line.chars();
    let n = chars.next().filter(|c| ('1'..='9').contains(c))?;
    let rest = chars.as_str().strip_prefix(". ")?;
    Some((n, rest))
}

/// ` 1  Extract one check …`, wrapped under its own text, `★ pick` after
/// the option the agent recommends.
fn option_lines(n: char, said: &str, width: usize) -> Vec<Line<'static>> {
    let picked = said.contains(PICK_MARK);
    let said = said.replace(PICK_MARK, "");
    let chip = format!(" {n} ");
    let indent = chip.chars().count() + 1;
    let mut lines = crate::ui::markdown::render(said.trim(), width.saturating_sub(indent).max(8));
    if picked {
        if let Some(last) = lines.last_mut() {
            last.spans.push(Span::styled(
                " ★ pick",
                Style::default()
                    .fg(accent_fg())
                    .add_modifier(Modifier::BOLD),
            ));
        }
    }
    lines
        .into_iter()
        .enumerate()
        .map(|(i, line)| {
            let lead = match i {
                0 => vec![
                    Span::styled(
                        chip.clone(),
                        Style::default()
                            .fg(Color::Black)
                            .bg(accent_fg())
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(" "),
                ],
                _ => vec![Span::raw(" ".repeat(indent))],
            };
            Line::from(lead.into_iter().chain(line.spans).collect::<Vec<_>>())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    }

    fn said(who: &str, mine: bool, agent: bool, text: &str) -> Comment {
        Comment {
            who: who.into(),
            mine,
            agent,
            text: text.into(),
            at: Some(1_000),
            ..Default::default()
        }
    }

    fn item(comments: Vec<Comment>, picks: u8) -> Item {
        Item {
            key: "k".into(),
            title: "t".into(),
            comments,
            picks,
            ..Default::default()
        }
    }

    // Each comment is its writer's block; the newest stands under its rule
    // at full strength, the ones before it dimmed.
    #[test]
    fn the_newest_comment_stands_apart_from_the_rest() {
        let thread = item(
            vec![
                said("Ivan", false, false, "Should this be 3.0.0?"),
                said("You", true, false, "Yes, bumped."),
            ],
            0,
        );
        let lines = lines(&thread, 60, 1_000 + 7_200);
        assert_eq!(
            text(&lines),
            [
                "▎ Ivan · 2h ago",
                "▎ Should this be 3.0.0?",
                "",
                format!("── newest {}", "─".repeat(50)).as_str(),
                "▎ You · 2h ago",
                "▎ Yes, bumped.",
            ]
        );
        assert_eq!(lines[1].spans[1].style.fg, Some(DIM_TEXT));
        assert_ne!(lines[5].spans[1].style.fg, Some(DIM_TEXT));
        assert_eq!(lines[4].spans[0].style.fg, Some(accent_fg()));
    }

    // A comment between the first and the newest keeps a few lines.
    #[test]
    fn a_long_middle_comment_is_cut() {
        let long: String = (1..=10).map(|n| format!("line {n}\n")).collect();
        let thread = item(
            vec![
                said("A", false, false, "root"),
                said("B", false, false, &long),
                said("C", false, false, "end"),
            ],
            0,
        );
        let shown = text(&lines(&thread, 60, 1_000));
        assert!(shown.contains(&"▎ line 6".to_string()), "{shown:?}");
        assert!(!shown.contains(&"▎ line 7".to_string()), "{shown:?}");
        assert!(shown.contains(&"▎ … 4 more lines".to_string()), "{shown:?}");
    }

    // The options of an agent's question are key chips; its pick is marked.
    #[test]
    fn a_questions_options_are_key_chips() {
        let asked = "Options:\n1. Extract one check. (my pick)\n2. Leave as is.\n\nWhich number?";
        let thread = item(
            vec![
                said("Review", false, true, "Two loops differ."),
                said("Claude", false, true, asked),
            ],
            2,
        );
        let shown = text(&lines(&thread, 60, 1_000));
        assert!(
            shown.contains(&"▎  1  Extract one check. ★ pick".to_string()),
            "{shown:?}"
        );
        assert!(
            shown.contains(&"▎  2  Leave as is.".to_string()),
            "{shown:?}"
        );
        assert!(shown.contains(&"▎ Which number?".to_string()), "{shown:?}");
    }

    #[test]
    fn an_item_without_comments_shows_its_body() {
        let mut plain = item(vec![], 0);
        plain.body = "just text".into();
        assert_eq!(text(&lines(&plain, 40, 0)), ["just text"]);
    }
}
