//! The Tasks tab's split, its default layout: every card in a list on the
//! left, the selected one's page on the right — its facts, its description
//! rendered as Markdown, its attachments as a table. `f` moves the keyboard
//! into the page, which turns the name and description into text fields;
//! Esc saves and hands it back. The list hides Done under its folded
//! header until `D`. The layout is the Sessions tab's
//! ([`crate::ui::split`]).

use super::ago;
use super::card::state_glyph;
use crate::app::{App, EditorField, TasksCommand, View};
use crate::keymap::{self, BoardKey};
use crate::models::SessionState;
use crate::tasks::store::{Artifact, TaskState, TaskStatus};
use crate::ui::artifacts::{added_by, display_name, kind_label, size_label};
use crate::ui::common::{priority_color, task_status_meta};
use crate::ui::palette::{
    accent_fg, kind_fg, selected_row_bg, separator_fg, tag_fg, DIM_TEXT, META_GRAY, SIDEBAR_TEXT,
};
use crate::ui::popups::{field_label, field_rows};
use crate::ui::split::{keep_row_in_view, page_title, render_row, SidebarRow, Split};
use crate::ui::{markdown, now_ms};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

/// Attachment rows the table shows before it scrolls.
const TABLE_ROWS: usize = 8;

pub(crate) fn render_task_page(frame: &mut Frame, area: Rect, app: &mut App) {
    let split = Split::of(area, app.view == View::TaskInfo);
    app.render.split = Default::default();
    app.render.split.page = split.page;
    if !split.sidebar.is_empty() {
        render_list(frame, split, app);
    }
    if !split.page.is_empty() {
        render_page(frame, split, app);
    }
    split.dim_unfocused(frame);
}

/// One row of the list: a column's header, a card under it, the blank row
/// between columns, or the hidden Done section's header.
enum Row<'a> {
    Column(TaskStatus, usize),
    Gap,
    /// Done while the list hides it: its count and the key that shows it.
    Folded(usize),
    Card {
        col: usize,
        row: usize,
        task: &'a TaskState,
    },
}

fn render_list(frame: &mut Frame, split: Split, app: &mut App) {
    let area = split.sidebar;
    let sessions = app.sessions_by_tmux();
    let mut rows: Vec<Row> = Vec::new();
    for (ci, status) in app.listed_columns() {
        let cards = app.task_display_column(status);
        if cards.is_empty() {
            continue;
        }
        if !rows.is_empty() {
            rows.push(Row::Gap);
        }
        rows.push(Row::Column(status, cards.len()));
        rows.extend(cards.into_iter().enumerate().map(|(ri, task)| Row::Card {
            col: ci,
            row: ri,
            task,
        }));
    }
    // Hidden cards still say they exist, as a filter does.
    let done = match app.tasks.shows_done() {
        true => 0,
        false => app.task_display_column(TaskStatus::Done).len(),
    };
    if done > 0 {
        if !rows.is_empty() {
            rows.push(Row::Gap);
        }
        rows.push(Row::Folded(done));
    }
    let show_key = keymap::key_for(
        app.keys.maps().board,
        BoardKey::Do(TasksCommand::ToggleDone),
    );
    let cursor = (app.tasks.col, app.tasks.row);
    let selected = rows
        .iter()
        .position(|r| matches!(r, Row::Card { col, row, .. } if (*col, *row) == cursor));
    let mut scroll = app.render.task_page_list_scroll;
    if let Some(sel) = selected {
        // Keep the column's header in view with its first card.
        let head = sel.saturating_sub(1);
        keep_row_in_view(&mut scroll, head, area.height);
        keep_row_in_view(&mut scroll, sel, area.height);
    }
    let mut targets = Vec::new();
    for (y, row) in rows
        .iter()
        .skip(scroll as usize)
        .take(area.height as usize)
        .enumerate()
    {
        let line = Rect::new(area.x, area.y + y as u16, area.width, 1);
        targets.push(match row {
            Row::Card { col, row, .. } => Some((*col, *row)),
            _ => None,
        });
        match row {
            Row::Column(status, n) => {
                render_column_header(frame, line, *status, *n, None);
            }
            Row::Folded(n) => {
                let hint = format!("{}: show ", show_key);
                render_column_header(frame, line, TaskStatus::Done, *n, Some(hint));
            }
            Row::Gap => {}
            Row::Card { col, row, task } => {
                let mark = match state_glyph(task, task.status, &sessions) {
                    Some((glyph, color)) => Span::styled(glyph, Style::default().fg(color)),
                    None => Span::styled("■", Style::default().fg(priority_color(task.priority))),
                };
                let on = (*col, *row) == cursor;
                render_row(
                    frame,
                    line,
                    SidebarRow {
                        mark,
                        name: task.name(),
                        name_style: Style::default().fg(SIDEBAR_TEXT),
                    },
                    on.then(|| split.cursor_bg()),
                );
            }
        }
    }
    drop(sessions);
    app.render.task_page_list_scroll = scroll;
    app.render.split.sidebar = area;
    app.render.split.rows = targets;
}

/// ` 󰄱 To-Do 2 ──────`: the column, its card count, then a rule to the
/// edge, as the Sessions list heads a project. A folded column (`hint` is
/// the key that unfolds it) is dimmed, and the hint ends its rule.
fn render_column_header(
    frame: &mut Frame,
    area: Rect,
    status: TaskStatus,
    n: usize,
    hint: Option<String>,
) {
    let (icon, color) = task_status_meta(status);
    let title_style = match hint {
        Some(_) => Style::default().fg(DIM_TEXT),
        None => Style::default().fg(color).add_modifier(Modifier::BOLD),
    };
    let title = format!(" {} {} ", icon, status.board_label());
    let count = format!("{} ", n);
    let hint = hint.map(|h| format!(" {}", h)).unwrap_or_default();
    let used = title.width() + count.width() + hint.width();
    let rule = "─".repeat((area.width as usize).saturating_sub(used));
    let line = Line::from(vec![
        Span::styled(title, title_style),
        Span::styled(count, Style::default().fg(DIM_TEXT)),
        Span::styled(rule, Style::default().fg(separator_fg())),
        Span::styled(hint, Style::default().fg(DIM_TEXT)),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

fn render_page(frame: &mut Frame, split: Split, app: &mut App) {
    app.render.task_fields.clear();
    let Some(t) = app.task_in_hand().cloned() else {
        frame.render_widget(split.page_block(Line::from(" No task ")), split.page);
        return;
    };
    let editing = app.view == View::TaskInfo;
    let sessions = app.sessions_by_tmux();
    let glyph = state_glyph(&t, t.status, &sessions);
    let state_word = state_word(&t, &sessions);
    drop(sessions);

    let mark = match glyph {
        Some((g, color)) => Span::styled(g, Style::default().fg(color)),
        None => {
            let (icon, color) = task_status_meta(t.status);
            Span::styled(icon, Style::default().fg(color))
        }
    };
    let block = split.page_block(page_title(mark, &t.name()));
    let inner = block.inner(split.page);
    frame.render_widget(block, split.page);
    let inner = Rect {
        x: inner.x + 1,
        width: inner.width.saturating_sub(2),
        ..inner
    };
    if inner.height < 6 || inner.width < 20 {
        return;
    }
    let now = now_ms() / 1000;
    let width = inner.width as usize;

    // Facts, then the attachments table at the foot, then the name and
    // description in the rows between.
    let mut head = vec![facts(&t, state_word, now)];
    if let Some(stats) = t.stats.as_ref() {
        head.push(Line::from(Span::styled(
            format!(
                "{} tokens · {} · {} session{}",
                stats.total_tokens(),
                stats.cost_label(),
                stats.sessions,
                if stats.sessions == 1 { "" } else { "s" }
            ),
            Style::default().fg(META_GRAY),
        )));
    }
    head.push(Line::raw(""));
    let n = t.artifacts.len();
    let table_h = (2 + n.clamp(1, TABLE_ROWS)) as u16;
    let head_h = head.len() as u16;
    frame.render_widget(
        Paragraph::new(head),
        Rect {
            height: head_h.min(inner.height),
            ..inner
        },
    );
    let body = Rect::new(
        inner.x,
        inner.y + head_h,
        inner.width,
        inner.height.saturating_sub(head_h + table_h + 1),
    );
    let field = app.tasks.editor.field;
    if editing {
        render_fields(frame, body, app, width);
    } else {
        render_preview(frame, body, &t, width);
    }

    let table_area = Rect::new(
        inner.x,
        inner.y + inner.height - table_h,
        inner.width,
        table_h,
    );
    let on_table = editing && field == EditorField::Attachments;
    let sel = app.tasks.info_sel.min(n.saturating_sub(1));
    let row_bg = on_table.then(selected_row_bg);
    render_table(frame, table_area, &t, sel, row_bg, on_table, now);
}

/// The description as Markdown, while the list has the keyboard.
fn render_preview(frame: &mut Frame, area: Rect, t: &TaskState, width: usize) {
    let h = area.height as usize;
    let mut lines = markdown::render(&t.prompt, width);
    if lines.len() > h && h > 0 {
        let hidden = lines.len() - (h - 1);
        lines.truncate(h - 1);
        lines.push(Line::from(Span::styled(
            format!("… {} more lines: f edits", hidden),
            Style::default().fg(DIM_TEXT),
        )));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

/// The name and the description as text fields, after `f`: the raw
/// Markdown, with the cursor in whichever field has it.
fn render_fields(frame: &mut Frame, area: Rect, app: &mut App, width: usize) {
    let editor = &app.tasks.editor;
    let field = editor.field;
    let (name_rows, name_cursor) = field_rows(
        &editor.name,
        field == EditorField::Name,
        width,
        "blank shows the description's first line",
    );
    let (desc_rows, desc_cursor) = crate::ui::popups::markdown_rows(
        &editor.description,
        field == EditorField::Description,
        width,
        "the plan, context, acceptance criteria: Markdown",
    );
    // Name label, its row, a gap, the description's label.
    let desc_h = (area.height as usize).saturating_sub(4).max(1);
    let scroll = &mut app.render.task_editor_scroll;
    if field == EditorField::Description {
        if desc_cursor < *scroll as usize {
            *scroll = desc_cursor as u16;
        } else if desc_cursor >= *scroll as usize + desc_h {
            *scroll = (desc_cursor + 1 - desc_h) as u16;
        }
    }
    *scroll = (*scroll).min(desc_rows.len().saturating_sub(desc_h) as u16);
    let top = *scroll as usize;

    let mut lines = vec![field_label("Name", field == EditorField::Name, "")];
    lines.extend(name_rows.into_iter().skip(name_cursor).take(1));
    lines.push(Line::raw(""));
    lines.push(field_label(
        "Description",
        field == EditorField::Description,
        if field == EditorField::Description {
            editor.markdown.label()
        } else {
            "Markdown"
        },
    ));
    lines.extend(desc_rows.into_iter().skip(top).take(desc_h));
    frame.render_widget(Paragraph::new(lines), area);

    // Where each field's rows landed, so a click can put the cursor there.
    let row =
        |y: u16, h: usize| Rect::new(area.x, area.y + y, area.width, h as u16).intersection(area);
    let fields = &mut app.render.task_fields;
    fields.push(row(1, 1), (EditorField::Name, name_cursor));
    fields.push(row(4, desc_h), (EditorField::Description, top));
}

/// The facts row: column, priority, kind, tags, folder, age, and the
/// agent's state in words — the card has room for its glyph only.
fn facts(t: &TaskState, state_word: Option<String>, now: u64) -> Line<'static> {
    let sep = || Span::styled("  ", Style::default());
    let (icon, color) = task_status_meta(t.status);
    let mut spans = vec![
        Span::styled(
            format!("{} {}", icon, t.status.board_label()),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
        sep(),
        Span::styled(
            format!(" {} ", t.priority.label()),
            Style::default()
                .fg(Color::Black)
                .bg(priority_color(t.priority))
                .add_modifier(Modifier::BOLD),
        ),
    ];
    if let Some(kind) = t.kind.as_deref() {
        spans.push(sep());
        spans.push(Span::styled(
            kind.to_string(),
            Style::default().fg(kind_fg()),
        ));
    }
    if !t.tags.is_empty() {
        spans.push(sep());
        let tags: Vec<String> = t.tags.iter().map(|tag| format!("#{}", tag)).collect();
        spans.push(Span::styled(tags.join(" "), Style::default().fg(tag_fg())));
    }
    if let Some(cwd) = t.cwd.as_deref() {
        spans.push(sep());
        spans.push(Span::styled(tilde(cwd), Style::default().fg(accent_fg())));
    }
    spans.push(sep());
    spans.push(Span::styled(
        ago(now, t.created_at),
        Style::default().fg(META_GRAY),
    ));
    if let Some(word) = state_word {
        spans.push(sep());
        spans.push(Span::styled(word, Style::default().fg(Color::Gray)));
    }
    Line::from(spans)
}

/// `cwd` with the home directory as `~`.
fn tilde(cwd: &str) -> String {
    match dirs::home_dir().and_then(|h| {
        std::path::Path::new(cwd)
            .strip_prefix(h)
            .ok()
            .map(|r| r.display().to_string())
    }) {
        Some(rest) if rest.is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest),
        None => cwd.to_string(),
    }
}

/// The agent's state spelled out: the card's own activity label (a
/// question, a PR) first, else what the session is doing.
fn state_word(
    t: &TaskState,
    sessions: &std::collections::HashMap<&str, &crate::models::SessionInfo>,
) -> Option<String> {
    let tmux = t.tmux.as_deref()?;
    if t.status != TaskStatus::Done {
        if let Some(item) = crate::tasks::activity::label(&t.task_id) {
            return Some(item.text);
        }
    }
    Some(
        match sessions.get(tmux).map(|s| &s.state) {
            Some(SessionState::Processing) => "working",
            Some(SessionState::Background) => "running in the background",
            Some(SessionState::WaitingForInput | SessionState::Question) => "needs input",
            Some(SessionState::Idle) if t.status == TaskStatus::Planning => "plan ready",
            Some(SessionState::Idle) => "idle",
            Some(SessionState::Starting) => "starting",
            Some(SessionState::Inactive) => "inactive",
            None if t.session_id.is_some() => "session ended, enter resumes",
            None => "starting",
        }
        .to_string(),
    )
}

/// The attachments table: kind (icon and word), name, who added it, size,
/// age. The selected row takes the cursor colour while the page has the
/// keyboard.
fn render_table(
    frame: &mut Frame,
    area: Rect,
    t: &TaskState,
    sel: usize,
    row_bg: Option<Color>,
    focused: bool,
    now: u64,
) {
    let n = t.artifacts.len();
    let width = area.width as usize;
    let (kind_w, from_w, size_w, age_w) = (8usize, 6usize, 10usize, 8usize);
    let name_w = width.saturating_sub(kind_w + from_w + size_w + age_w + 4);
    let head_style = Style::default().fg(DIM_TEXT).add_modifier(Modifier::BOLD);
    let mut lines = vec![
        Line::from(vec![
            Span::styled(
                "Attachments",
                match focused {
                    true => Style::default()
                        .fg(accent_fg())
                        .add_modifier(Modifier::BOLD),
                    false => Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                },
            ),
            Span::styled(
                match n {
                    0 => String::new(),
                    _ => format!("  {}/{}", sel + 1, n),
                },
                Style::default().fg(DIM_TEXT),
            ),
        ]),
        Line::from(Span::styled(
            format!(
                "{} {} {} {} {}",
                cell("Kind", kind_w),
                cell("Name", name_w),
                cell("From", from_w),
                cell("Size", size_w),
                cell("Added", age_w),
            ),
            head_style,
        )),
    ];
    if n == 0 {
        lines.push(Line::from(Span::styled(
            "none yet: a attaches a file or URL, p pastes the clipboard as a note",
            Style::default().fg(Color::DarkGray),
        )));
    }
    let top = (sel + 1).saturating_sub(TABLE_ROWS);
    for (i, a) in t.artifacts.iter().enumerate().skip(top).take(TABLE_ROWS) {
        lines.push(
            table_row(
                a,
                t.lead_artifact == Some(i),
                [kind_w, name_w, from_w, size_w, age_w],
                now,
            )
            .patch_style(match (i == sel, row_bg) {
                (true, Some(bg)) => Style::default().bg(bg),
                _ => Style::default(),
            }),
        );
    }
    frame.render_widget(Paragraph::new(lines), area);
}

fn table_row(a: &Artifact, lead: bool, w: [usize; 5], now: u64) -> Line<'static> {
    let (icon, word) = kind_label(a);
    let mut name = display_name(a);
    if lead {
        name.push_str("  (lead)");
    }
    let from = added_by(a);
    let from_style = match from {
        "agent" => Style::default().fg(Color::Rgb(150, 170, 220)),
        _ => Style::default().fg(Color::Rgb(220, 190, 140)),
    };
    let kind_style = Style::default().fg(Color::Rgb(190, 160, 220));
    Line::from(vec![
        Span::styled(cell(&format!("{} {}", icon, word), w[0]), kind_style),
        Span::raw(" "),
        Span::styled(
            cell(&name, w[1]),
            Style::default().fg(Color::Rgb(220, 220, 228)),
        ),
        Span::raw(" "),
        Span::styled(cell(from, w[2]), from_style),
        Span::raw(" "),
        Span::styled(cell(&size_label(a), w[3]), Style::default().fg(META_GRAY)),
        Span::raw(" "),
        Span::styled(
            cell(&ago(now, a.added_at), w[4]),
            Style::default().fg(META_GRAY),
        ),
    ])
}

/// `text` cut or padded to `w` display columns.
fn cell(text: &str, w: usize) -> String {
    let text = text.lines().next().unwrap_or_default();
    let cut = if text.width() > w {
        crate::models::first_line_truncated(text, w)
    } else {
        text.to_string()
    };
    let pad = w.saturating_sub(cut.width());
    format!("{}{}", cut, " ".repeat(pad))
}

// Unix-only: these build an App over the on-disk store, which
// `with_temp_home` isolates by redirecting $HOME.
#[cfg(all(test, unix))]
mod tests {
    use crate::app::App;
    use crate::models::{SessionInfo, SessionState};
    use crate::test_util::with_temp_home;
    use crate::ui::common::buffer_to_string;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn render(app: &mut App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("terminal");
        terminal
            .draw(|f| super::render_task_page(f, f.area(), app))
            .expect("render");
        buffer_to_string(terminal.backend().buffer())
    }

    #[test]
    fn the_page_says_that_a_command_still_runs() {
        with_temp_home(|| {
            let mut app = App::new();
            let id = app.tasks.board.add("watch the build").unwrap().unwrap();
            app.tasks
                .board
                .assign(&id, "/tmp", "claude", "mux-1")
                .unwrap();
            app.sessions.last_sessions = vec![SessionInfo {
                state: SessionState::Background,
                tmux_session: Some("mux-1".into()),
                ..crate::test_util::session_info()
            }];
            app.focus_task(&id);

            let out = render(&mut app);
            assert!(out.contains("running in the background"), "{out}");
            assert!(!out.contains("needs input"), "{out}");
        });
    }

    #[test]
    fn the_page_previews_markdown_and_f_edits_it_in_place() {
        with_temp_home(|| {
            let mut app = App::new();
            app.tasks.board.add("other card").unwrap();
            let id = app
                .tasks
                .board
                .add_named(
                    "Rate limiter",
                    "# Plan\n\n- **token** bucket",
                    vec![],
                    Default::default(),
                )
                .unwrap()
                .unwrap();
            crate::ops::task::task_artifact_add(&id, "https://example.com/spec", None, None, false)
                .unwrap();
            crate::ops::task::task_artifact_add_text(&id, "Waiting: which store?", "cli").unwrap();
            app.tasks.reload();
            app.focus_task(&id);

            // The list has the keyboard: the description reads as Markdown.
            let out = render(&mut app);
            for want in [
                "To-Do",
                "other card",
                "Rate limiter",
                "• token bucket",
                "Attachments",
                "link",
                "example.com",
                "agent",
                "Waiting: which store?",
            ] {
                assert!(out.contains(want), "{want}:\n{out}");
            }
            assert!(!out.contains("**"), "markdown marks rendered:\n{out}");

            // `f`: the page takes the keyboard and shows the text to edit.
            assert!(app.enter_task_info());
            let out = render(&mut app);
            assert!(out.contains("- **token** bucket"), "raw text:\n{out}");
            assert!(out.contains("Description"), "{out}");

            app.tasks.editor.description.insert_str("\n- refill");
            app.close_task_info();
            assert_eq!(app.view, crate::app::View::Grid);
            let t = app.tasks.board.get(&id).unwrap();
            assert_eq!(t.prompt, "# Plan\n\n- **token** bucket\n- refill");
            assert_eq!(t.title.as_deref(), Some("Rate limiter"));
        });
    }

    #[test]
    fn the_page_acts_on_the_card_it_edits() {
        with_temp_home(|| {
            let mut app = App::new();
            let id = app.tasks.board.add("held").unwrap().unwrap();
            app.tasks.board.add("other").unwrap();
            app.focus_task(&id);
            assert!(app.enter_task_info());
            // The list cursor drifts (a reload reordered it); the page keeps
            // its card.
            app.tasks.row = 1;
            assert_eq!(app.task_in_hand().unwrap().task_id, id);
            app.attach_text_to_selected("note for held").unwrap();
            assert_eq!(app.tasks.board.get(&id).unwrap().artifacts.len(), 1);
        });
    }

    #[test]
    fn the_list_folds_done_until_d() {
        with_temp_home(|| {
            let mut app = App::new();
            let open = app.tasks.board.add("open card").unwrap().unwrap();
            let done = app.tasks.board.add("done card").unwrap().unwrap();
            app.tasks
                .board
                .set_status(&done, crate::tasks::store::TaskStatus::Done)
                .unwrap();
            app.focus_task(&open);
            assert!(!app.tasks.show_done);

            // Folded: the count and the key, not the card; the cursor
            // cannot walk into it.
            let out = render(&mut app);
            assert!(out.contains("D: show"), "{out}");
            assert!(!out.contains("done card"), "{out}");
            app.task_page_step(1);
            assert_eq!(app.selected_board_task().unwrap().task_id, open);

            // `D` unfolds it, and the cursor reaches the Done card.
            app.toggle_show_done();
            let out = render(&mut app);
            assert!(out.contains("done card"), "{out}");
            assert!(!out.contains("D: show"), "{out}");
            app.task_page_step(1);
            assert_eq!(app.selected_board_task().unwrap().task_id, done);

            // Folding it again takes the cursor to the card above.
            app.toggle_show_done();
            assert_eq!(app.selected_board_task().unwrap().task_id, open);

            // A card asked for by id is shown, Done or not.
            app.focus_task(&done);
            assert!(app.tasks.show_done);
            assert_eq!(app.selected_board_task().unwrap().task_id, done);
        });
    }

    fn click(column: u16, row: u16) -> crossterm::event::MouseEvent {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    /// The screen row the list drew `task`'s card on.
    fn row_of(app: &App, task: &str) -> u16 {
        let split = &app.render.split;
        let at = split
            .rows
            .iter()
            .position(|item| {
                item.and_then(|(col, row)| {
                    let status = crate::app::visible_task_columns()[col];
                    app.task_display_column(status).get(row).copied()
                })
                .is_some_and(|t| t.task_id == task)
            })
            .expect("card drawn");
        split.sidebar.y + at as u16
    }

    // The split answers the mouse as the Sessions one does: a card's row
    // takes the cursor, the page takes the keyboard, and the list takes it
    // back, saving the page as Esc would.
    #[test]
    fn a_click_picks_a_card_and_the_page_takes_the_keyboard() {
        with_temp_home(|| {
            let mut app = App::new();
            app.current_tab = crate::app::Tab::Tasks;
            let first = app.tasks.board.add("first").unwrap().unwrap();
            let second = app.tasks.board.add("second").unwrap().unwrap();
            app.focus_task(&first);
            assert!(app.wants_mouse());

            render(&mut app);
            app.mouse(click(3, row_of(&app, &second)));
            assert_eq!(app.selected_board_task().unwrap().task_id, second);

            let page = app.render.split.page;
            app.mouse(click(page.x + 5, page.y + 5));
            assert_eq!(app.view, crate::app::View::TaskInfo);
            assert!(app.wants_mouse());

            render(&mut app);
            app.tasks.editor.description.insert_str("edited");
            app.mouse(click(3, row_of(&app, &first)));
            assert_eq!(app.view, crate::app::View::Grid);
            assert_eq!(app.selected_board_task().unwrap().task_id, first);
            assert_eq!(app.tasks.board.get(&second).unwrap().prompt, "secondedited");
        });
    }

    #[test]
    fn the_list_walks_across_columns() {
        with_temp_home(|| {
            let mut app = App::new();
            let a = app.tasks.board.add("first").unwrap().unwrap();
            let b = app.tasks.board.add("second").unwrap().unwrap();
            app.tasks
                .board
                .assign(&b, "/tmp", "claude", "mux-b")
                .unwrap();
            app.focus_task(&a);
            app.task_page_step(1);
            assert_eq!(app.selected_board_task().unwrap().task_id, b);
            app.task_page_step(1);
            assert_eq!(
                app.selected_board_task().unwrap().task_id,
                b,
                "stops at the end"
            );
            app.task_page_step(-1);
            assert_eq!(app.selected_board_task().unwrap().task_id, a);
        });
    }
}
