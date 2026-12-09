//! Inbox tab: what waits on you down the side, grouped as the source groups
//! it, and the selected item's page beside it.
//!
//! A row's dot says what the item wants: blue when it offers options to
//! pick, as a session asking a question is; green when it waits for you to
//! read it and act; gray when you already did your part. A source that
//! names the item's `color` has the last word on it. A thread's page
//! opens on its newest word, where the news is, and `pgup` reads back; any
//! other page opens at its top.
//!
//! - `thread`: an item's conversation, comment by comment

use crate::app::{App, Explanation, Picked, Row};
use crate::ui::common::{state_dot, Dot};
use crate::ui::palette::{accent_fg, separator_fg, DIM_TEXT, LABEL_GRAY, MUTED_TEXT};
use crate::ui::split::{keep_row_in_view, page_title, project_line, render_row, SidebarRow, Split};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

mod thread;

pub(crate) fn render_inbox_body(frame: &mut Frame, area: Rect, app: &mut App) {
    app.render.split = Default::default();
    if area.height < 2 || area.width < 10 {
        return;
    }
    if app.inbox.items().is_empty() {
        render_empty(frame, area, app);
        return;
    }
    let split = Split::of(area, false);
    app.render.split.page = split.page;
    render_list(frame, split, app);
    if !split.page.is_empty() {
        render_page(frame, split, app);
    }
    split.dim_unfocused(frame);
}

/// Before any source answered, or once nothing waits: say which, and why
/// a source failed.
fn render_empty(frame: &mut Frame, area: Rect, app: &App) {
    let inbox = &app.inbox;
    let mut lines = vec![Line::from(Span::styled(
        match (inbox.loaded(), inbox.hidden.len()) {
            (false, _) => " Asking sources …".to_string(),
            (true, 0) => " Nothing waits on you.".to_string(),
            (true, n) => format!(" Nothing waits on you. {n} hidden until they move on."),
        },
        Style::default().fg(DIM_TEXT),
    ))];
    lines.extend(error_lines(app));
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
}

fn error_lines(app: &App) -> Vec<Line<'static>> {
    app.inbox
        .errors()
        .map(|e| {
            Line::from(Span::styled(
                format!(" {e}"),
                Style::default().fg(Dot::Failed.steady()),
            ))
        })
        .collect()
}

/// An item's dot: blue while it offers options, gray once you did your
/// part, green otherwise.
fn dot(picked: &Picked) -> Dot {
    match (picked.item.picks, picked.item.done) {
        (0, true) => Dot::Resting,
        (0, false) => Dot::Waiting,
        _ => Dot::Asking,
    }
}

/// An item's dot as drawn: in the colour its source names, else its
/// [`dot`]'s.
fn mark(picked: &Picked) -> Span<'static> {
    match picked.item.color {
        Some(color) => Span::styled(state_dot(), Style::default().fg(color.0)),
        None => dot(picked).span(),
    }
}

fn render_list(frame: &mut Frame, split: Split, app: &mut App) {
    let errors = error_lines(app);
    let area = split.sidebar;
    let list_h = area.height.saturating_sub(errors.len() as u16);
    app.render.split.sidebar = area;

    let inbox = &app.inbox;
    let rows = inbox.rows();
    let selected_key = inbox.selected().map(|p| p.item.key.clone());
    let selected_row = rows
        .iter()
        .position(|r| matches!(r, Row::Item(p) if Some(&p.item.key) == selected_key.as_ref()))
        .unwrap_or(0);
    let scroll = &mut app.render.inbox_scroll;
    keep_row_in_view(scroll, selected_row, list_h);
    // The first item of a group or a section brings its headings into view
    // with it.
    let mut top = selected_row;
    while top > 0 && !matches!(rows[top - 1], Row::Item(_) | Row::Gap) {
        top -= 1;
    }
    if (*scroll as usize) > top && (*scroll as usize) <= selected_row {
        *scroll = top as u16;
    }
    let first = *scroll as usize;

    let mut item_index = rows[..first]
        .iter()
        .filter(|r| matches!(r, Row::Item(_)))
        .count();
    let mut targets = Vec::new();
    for (i, row) in rows.iter().enumerate().skip(first).take(list_h as usize) {
        let line = Rect::new(area.x, area.y + (i - first) as u16, area.width, 1);
        match row {
            Row::Gap => targets.push(None),
            Row::Section(section, count) => {
                frame.render_widget(Paragraph::new(section_line(section, *count)), line);
                targets.push(None);
            }
            Row::Project(name) => {
                frame.render_widget(Paragraph::new(project_line(name, area.width)), line);
                targets.push(None);
            }
            Row::Group(group) => {
                frame.render_widget(Paragraph::new(group_line(group, area.width)), line);
                targets.push(None);
            }
            Row::Item(picked) => {
                let cursor = (i == selected_row).then(|| split.cursor_bg());
                // Done is quieter: there is nothing left for you in it.
                let name = match picked.item.done {
                    true => LABEL_GRAY,
                    false => Color::White,
                };
                let row = SidebarRow {
                    mark: mark(picked),
                    name: picked.item.title.clone(),
                    name_style: Style::default().fg(name),
                };
                render_row(frame, line, row, cursor);
                targets.push(Some((0, item_index)));
                item_index += 1;
            }
        }
    }
    app.render.split.rows = targets;

    if !errors.is_empty() {
        let band = Rect::new(area.x, area.y + list_h, area.width, area.height - list_h);
        frame.render_widget(Paragraph::new(errors), band);
    }
}

/// A section's heading: its icon and name in the accent, and how many
/// items are on show in it.
fn section_line(section: &crate::inbox::Section, count: usize) -> Line<'static> {
    let style = Style::default()
        .fg(accent_fg())
        .add_modifier(Modifier::BOLD);
    let mut spans = vec![Span::raw(" ")];
    if let Some(icon) = section.icon.as_deref() {
        spans.push(Span::styled(format!("{icon} "), style));
    }
    spans.push(Span::styled(section.name.clone(), style));
    spans.push(Span::styled(
        format!(" {count}"),
        Style::default().fg(MUTED_TEXT),
    ));
    Line::from(spans)
}

/// A group's heading: its title, and its note after it while it fits.
fn group_line(group: &crate::inbox::Group, width: u16) -> Line<'static> {
    let room = (width as usize).saturating_sub(1);
    let title = crate::models::first_line_truncated(&group.title, room);
    let mut spans = vec![
        Span::raw(" "),
        Span::styled(
            title.clone(),
            Style::default().fg(LABEL_GRAY).add_modifier(Modifier::BOLD),
        ),
    ];
    let left = room.saturating_sub(title.chars().count());
    if let Some(note) = group
        .note
        .as_deref()
        .filter(|n| n.chars().count() + 3 <= left)
    {
        spans.push(Span::styled(
            format!(" · {note}"),
            Style::default().fg(MUTED_TEXT),
        ));
    }
    Line::from(spans)
}

/// An explanation as the page draws it: its Markdown, or why there is none
/// yet.
fn explanation_lines(explanation: &Explanation, width: usize) -> Vec<Line<'static>> {
    let quiet = |text: String| {
        vec![Line::from(Span::styled(
            text,
            Style::default().fg(MUTED_TEXT),
        ))]
    };
    match explanation {
        Explanation::Asked => quiet("explaining… this takes up to a minute".into()),
        Explanation::Said(text) => crate::ui::markdown::render(text, width),
        Explanation::Failed(e) => quiet(format!("no explanation: {e} · e twice asks again")),
    }
}

/// The selected item: framed with its dot and who has the newest word, its
/// place on the right; inside, its group and the group's note, what it
/// offers, then its thread (see `thread`), shown from the end.
fn render_page(frame: &mut Frame, split: Split, app: &mut App) {
    let Some(picked) = app.inbox.selected() else {
        return;
    };
    let item = picked.item;
    let who = [item.kind.as_deref(), item.who.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    let mut block = split.page_block(page_title(mark(&picked), &who));
    if let Some(place) = item.place.as_deref() {
        block = block.title(
            Line::from(Span::styled(
                format!(" {place} "),
                Style::default().fg(MUTED_TEXT),
            ))
            .right_aligned(),
        );
    }
    let inner = block.inner(split.page);
    frame.render_widget(block, split.page);
    if inner.height < 4 || inner.width < 20 {
        return;
    }
    let inner = Rect::new(inner.x + 1, inner.y, inner.width - 2, inner.height);
    let width = inner.width as usize;

    // A thread lives in its group (a pull request); anything else is its
    // own subject.
    let thread = !item.comments.is_empty();
    let subject = match thread {
        true => &picked.group.title,
        false => &item.title,
    };
    let mut head = vec![Line::from(Span::styled(
        crate::models::first_line_truncated(subject, width),
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    ))];
    if let Some(note) = picked.group.note.as_deref() {
        head.push(Line::from(Span::styled(
            note.to_string(),
            Style::default().fg(MUTED_TEXT),
        )));
    }
    if app.inbox.explanation(&item.key).is_some() {
        head.push(Line::from(Span::styled(
            "in plain words · e shows the item again",
            Style::default().fg(accent_fg()),
        )));
    } else if item.picks > 0 {
        head.push(Line::from(Span::styled(
            format!("1–{} picks an option", item.picks),
            Style::default().fg(accent_fg()),
        )));
    }
    head.push(Line::from(Span::styled(
        "─".repeat(width),
        Style::default().fg(separator_fg()),
    )));
    let head_h = (head.len() as u16).min(inner.height);
    frame.render_widget(
        Paragraph::new(head),
        Rect::new(inner.x, inner.y, inner.width, head_h),
    );

    let body = Rect::new(
        inner.x,
        inner.y + head_h,
        inner.width,
        inner.height - head_h,
    );
    let explanation = app.inbox.explanation(&item.key).cloned();
    let lines = match &explanation {
        Some(explanation) => explanation_lines(explanation, width),
        None => thread::lines(item, width, crate::persist::now_unix_secs()),
    };
    let room = body.height as usize;
    let most = lines.len().saturating_sub(room) as i32;
    let opens_at = match thread && explanation.is_none() {
        true => most,
        false => 0,
    };
    let scroll = &mut app.inbox.page_scroll;
    let start = (opens_at - *scroll).clamp(0, most);
    *scroll = opens_at - start;
    let start = start as usize;
    let shown: Vec<Line> = lines.into_iter().skip(start).take(room).collect();
    frame.render_widget(Paragraph::new(shown), body);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::inbox::{Comment, Group, Item, Listing};
    use crate::ui::common::buffer_to_string;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn render(app: &mut App, w: u16, h: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("terminal");
        terminal
            .draw(|f| render_inbox_body(f, f.area(), app))
            .expect("render");
        buffer_to_string(terminal.backend().buffer())
    }

    fn listing() -> Listing {
        Listing {
            groups: vec![Group {
                title: "hub#31 Route bug reports".into(),
                note: Some("4 with pr-fix".into()),
                items: vec![
                    Item {
                        key: "a@1".into(),
                        kind: Some("question".into()),
                        title: "Is a duplicate branch acceptable?".into(),
                        place: Some("mod.rs:75".into()),
                        who: Some("Claude".into()),
                        comments: vec![Comment {
                            who: "Claude".into(),
                            agent: true,
                            text: (1..=40).map(|n| format!("line {n}\n")).collect(),
                            ..Default::default()
                        }],
                        picks: 3,
                        ..Default::default()
                    },
                    Item {
                        key: "b@1".into(),
                        title: "repo#7 Review me".into(),
                        body: (1..=40).map(|n| format!("para {n}\n")).collect(),
                        done: true,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
        }
    }

    // The group heads its items, the note beside it; the page names the
    // options and ends on the body's last line.
    #[test]
    fn the_list_groups_items_and_the_page_shows_the_newest_word() {
        crate::test_util::with_temp_home(|| {
            let mut app = App::new();
            app.inbox.update("bb", Ok(listing()), &["bb"]);
            let out = render(&mut app, 120, 16);
            let rows: Vec<&str> = out.lines().collect();
            assert!(rows[0].starts_with(" hub#31 Route bug reports "), "{out}");
            assert!(rows[2].contains("│ 4 with pr-fix"), "{out}");
            assert!(rows[1].starts_with(" ● Is a duplicate branch"), "{out}");
            assert!(out.contains("question · Claude"), "{out}");
            assert!(out.contains("mod.rs:75"), "{out}");
            assert!(out.contains("1–3 picks an option"), "{out}");
            assert!(out.contains("line 40") && !out.contains("line 1 "), "{out}");
            assert_eq!(
                app.render.split.rows[..3],
                [None, Some((0, 0)), Some((0, 1))]
            );
        });
    }

    // A page that is not a thread opens at its top, under its own title;
    // an item you did your part on is gray.
    #[test]
    fn a_plain_page_opens_at_its_top_under_its_own_title() {
        crate::test_util::with_temp_home(|| {
            let mut app = App::new();
            app.inbox.update("bb", Ok(listing()), &["bb"]);
            app.inbox.nav(1);
            let out = render(&mut app, 120, 16);
            assert!(out.contains("│ repo#7 Review me"), "{out}");
            assert!(out.contains("para 1 ") && !out.contains("para 40"), "{out}");
            assert_eq!(
                dot(&app.inbox.selected().unwrap()),
                crate::ui::common::Dot::Resting
            );

            // pgdn reads on; it stops at the end.
            for _ in 0..10 {
                app.execute(crate::app::Command::Inbox(
                    crate::app::InboxCommand::PageDown,
                ));
            }
            let out = render(&mut app, 120, 16);
            assert!(out.contains("para 40") && !out.contains("para 1 "), "{out}");
        });
    }

    // A click on an item's row puts the cursor on it; headings take none.
    #[test]
    fn a_click_on_a_row_selects_its_item() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        crate::test_util::with_temp_home(|| {
            let mut app = App::new();
            app.current_tab = crate::app::Tab::Inbox;
            app.inbox.update("bb", Ok(listing()), &["bb"]);
            render(&mut app, 120, 16);
            assert!(app.wants_mouse());
            let click = |row| MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: 3,
                row,
                modifiers: KeyModifiers::NONE,
            };

            app.mouse(click(2));
            assert_eq!(app.inbox.selected().unwrap().item.key, "b@1");
            app.mouse(click(0));
            assert_eq!(app.inbox.selected().unwrap().item.key, "b@1");
            app.mouse(click(1));
            assert_eq!(app.inbox.selected().unwrap().item.key, "a@1");
        });
    }

    // The colour a source names paints the dot in the list and on the
    // page; a colour that is not one fails the listing, not the frame.
    #[test]
    fn a_source_names_its_items_colour() {
        crate::test_util::with_temp_home(|| {
            let parsed: Listing = serde_json::from_str(
                r#"{"groups": [{"items": [{"key": "a", "title": "Fix it", "color": "yellow"}]}]}"#,
            )
            .unwrap();
            let mut app = App::new();
            app.inbox.update("bb", Ok(parsed), &["bb"]);
            let mut terminal = Terminal::new(TestBackend::new(80, 6)).expect("terminal");
            terminal
                .draw(|f| render_inbox_body(f, f.area(), &mut app))
                .expect("render");
            let buffer = terminal.backend().buffer();
            let dots: Vec<Color> = buffer
                .content()
                .iter()
                .filter(|cell| cell.symbol() == state_dot())
                .map(|cell| cell.fg)
                .collect();
            assert_eq!(dots, [Color::Yellow, Color::Yellow]);

            let bad =
                r#"{"groups": [{"items": [{"key": "a", "title": "t", "color": "mauve-ish"}]}]}"#;
            assert!(serde_json::from_str::<Listing>(bad).is_err());
        });
    }

    #[test]
    fn a_failed_source_says_why() {
        crate::test_util::with_temp_home(|| {
            let mut app = App::new();
            app.inbox.update("bb", Err("bb: offline".into()), &["bb"]);
            let out = render(&mut app, 80, 6);
            assert!(out.contains("Asking sources"), "{out}");
            assert!(out.contains("bb: offline"), "{out}");
        });
    }

    #[test]
    fn narrow_screens_do_not_panic() {
        crate::test_util::with_temp_home(|| {
            let mut app = App::new();
            app.inbox.update("bb", Ok(listing()), &["bb"]);
            for (w, h) in [(12, 3), (40, 8), (60, 2), (200, 50)] {
                let _ = render(&mut app, w, h);
            }
        });
    }
}
