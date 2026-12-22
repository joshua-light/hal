//! Split layout: a narrow session list on the left, the selected session's
//! live pane docked on the right — an editor's sidebar and buffer.
//!
//! The sidebar reads like an explorer tree. Each project opens with its
//! name and a horizontal rule to the edge, and its sessions follow beneath
//! it, terminals set off by a gap. A session row is only the dot and the
//! title, one row each; `[ui].session_activity` adds a second, dim one with
//! what the session is doing.

use super::{
    dot_color, hold_header_above, keep_in_view, render_hold_header, render_no_sessions, row_title,
    session_mark, CardMarks,
};
use crate::app::{App, Dock, View};
use crate::models::{first_line_truncated, ProjectGroup, SessionInfo, SessionKind, SessionState};
use crate::ui::now_ms;
use crate::ui::palette::{
    handoff_row_bg, selected_handoff_row_bg, unfocused_handoff_row_bg, DIM_TEXT,
};
use crate::ui::split::{project_line, Split};
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use tui_term::widget::{Cursor, PseudoTerminal};

pub(super) fn render_split(frame: &mut Frame, area: Rect, app: &mut App) {
    let split = Split::of(area, app.view == View::Dock);
    app.render.split.page = split.page;
    let activity_on = crate::config::get().ui.session_activity;
    render_sidebar(frame, split, app, activity_on);
    if !split.page.is_empty() {
        render_dock(frame, split, app);
    }
    split.dim_unfocused(frame);
}

/// One sidebar row, top to bottom.
enum Row<'a> {
    /// The On hold section's header, above the first held project.
    Hold,
    Project(&'a ProjectGroup),
    Session {
        group: usize,
        index: usize,
        session: &'a SessionInfo,
    },
    /// What the session above is doing.
    Activity {
        group: usize,
        index: usize,
        session: &'a SessionInfo,
        text: String,
    },
    Gap,
}

/// Every row of the sidebar, in order. Terminals already trail their
/// project (see `App::rebuild_groups`), so one pass that leaves a gap above
/// the first terminal builds the tree.
fn rows(app: &App, activity_on: bool) -> Vec<Row<'_>> {
    let groups = &app.sessions.groups;
    let mut rows = Vec::new();
    for (gi, group) in groups.iter().enumerate() {
        if hold_header_above(groups, gi) > 0 {
            rows.push(Row::Hold);
        }
        rows.push(Row::Project(group));
        for (si, session) in group.sessions.iter().enumerate() {
            let first_terminal = session.kind == SessionKind::Terminal
                && si > 0
                && group.sessions[si - 1].kind != SessionKind::Terminal;
            if first_terminal {
                rows.push(Row::Gap);
            }
            rows.push(Row::Session {
                group: gi,
                index: si,
                session,
            });
            let activity = activity_on.then(|| session.activity()).flatten();
            if let Some(text) = activity {
                rows.push(Row::Activity {
                    group: gi,
                    index: si,
                    session,
                    text,
                });
            }
        }
        rows.push(Row::Gap);
    }
    rows
}

fn render_sidebar(frame: &mut Frame, split: Split, app: &mut App, activity_on: bool) {
    let area = split.sidebar;
    app.render.split.sidebar = area;
    app.render.split.rows.clear();
    if app.sessions.groups.is_empty() {
        render_no_sessions(frame, area);
        return;
    }

    let mut scroll = app.render.grid_scroll;
    let rows = rows(app, activity_on);
    let (sel_group, sel_in_group) = (app.sessions.sel_group, app.sessions.sel_in_group);
    let selected = rows.iter().position(|r| {
        matches!(r, Row::Session { group, index, .. } if (*group, *index) == (sel_group, sel_in_group))
    });
    // The selected project's first row: its bar, or the On hold header
    // right above it.
    let group_top = rows
        .iter()
        .position(|r| matches!(r, Row::Session { group, .. } if *group == sel_group))
        .and_then(|first| {
            rows[..first]
                .iter()
                .rposition(|r| matches!(r, Row::Project(_)))
        })
        .map(|bar| bar - usize::from(bar > 0 && matches!(rows[bar - 1], Row::Hold)));
    if let (Some(sel), Some(top)) = (selected, group_top) {
        let two_rows = matches!(rows.get(sel + 1), Some(Row::Activity { .. }));
        keep_in_view(
            &mut scroll,
            top as u16,
            sel as u16,
            sel as u16 + 1 + u16::from(two_rows),
            area.height,
        );
    }

    let now = now_ms();
    let visible = rows.iter().skip(scroll as usize).take(area.height as usize);
    for (y, row) in visible.enumerate() {
        let line = Rect::new(area.x, area.y + y as u16, area.width, 1);
        match row {
            Row::Hold => render_hold_header(frame, line, &app.sessions.groups),
            Row::Project(group) => {
                frame.render_widget(Paragraph::new(project_line(&group.name, line.width)), line)
            }
            Row::Session {
                group,
                index,
                session,
            } => {
                let marks = CardMarks::of(app, *group, *index, session);
                render_session(frame, line, session, marks, split, now);
            }
            Row::Activity {
                group,
                index,
                session,
                text,
            } => {
                let marks = CardMarks::of(app, *group, *index, session);
                render_activity(frame, line, text, marks, split);
            }
            Row::Gap => {}
        }
    }
    let hits = rows
        .iter()
        .skip(scroll as usize)
        .take(area.height as usize)
        .map(|r| match r {
            Row::Session { group, index, .. } | Row::Activity { group, index, .. } => {
                Some((*group, *index))
            }
            _ => None,
        })
        .collect();
    drop(rows);
    app.render.grid_scroll = scroll;
    app.render.split.rows = hits;
}

/// ` ● title…`: the state dot and the title. The cursor and the handoff
/// mark are the row's background, see [`row_background`].
fn render_session(
    frame: &mut Frame,
    area: Rect,
    session: &SessionInfo,
    marks: CardMarks,
    split: Split,
    now: u64,
) {
    let dot = dot_color(&session.state, marks, now);
    let mut spans = vec![Span::raw(" ")];
    spans.push(Span::styled(
        format!("{} ", session_mark(session)),
        Style::default().fg(dot),
    ));
    let used: usize = spans.iter().map(|s| s.content.chars().count()).sum();
    let (title, title_style) = row_title(
        session,
        marks,
        (area.width as usize).saturating_sub(used + 1),
    );
    spans.push(Span::styled(title, title_style));

    let mut row = Paragraph::new(Line::from(spans));
    if let Some(bg) = row_background(marks, split) {
        row = row.style(Style::default().bg(bg));
    }
    frame.render_widget(row, area);
}

/// The row under a session's title, starting where the title does. It shares
/// the title's background, so the cursor covers both.
fn render_activity(frame: &mut Frame, area: Rect, text: &str, marks: CardMarks, split: Split) {
    const INDENT: usize = 3;
    let room = (area.width as usize).saturating_sub(INDENT + 1);
    let text = first_line_truncated(text, room);
    let mut row =
        Paragraph::new(format!("{:INDENT$}{text}", "")).style(Style::default().fg(DIM_TEXT));
    if let Some(bg) = row_background(marks, split) {
        row = row.style(Style::default().fg(DIM_TEXT).bg(bg));
    }
    frame.render_widget(row, area);
}

/// A session row's background: blue for the handoff mark, lifted under the
/// cursor; gray for the cursor alone; none otherwise. The cursor fades
/// while the dock has the keyboard (see [`Split::cursor_bg`]).
fn row_background(marks: CardMarks, split: Split) -> Option<Color> {
    match (marks.selected, marks.handoff) {
        (true, true) if split.page_focused => Some(unfocused_handoff_row_bg()),
        (true, true) => Some(selected_handoff_row_bg()),
        (false, true) => Some(handoff_row_bg()),
        (true, false) => Some(split.cursor_bg()),
        (false, false) => None,
    }
}

/// The dock: a rounded frame titled with the selected session, around its
/// live pane — or, when there is no pane to show, a word on why. The frame
/// lights up while the keyboard is inside.
fn render_dock(frame: &mut Frame, split: Split, app: &mut App) {
    let (area, focused) = (split.page, split.page_focused);
    let session = app.selected_session_info().cloned();
    let now = now_ms();

    let title = match session.as_ref() {
        Some(s) => {
            let marks = CardMarks {
                held: app.sessions.holds.contains(&s.session_id),
                ..CardMarks::default()
            };
            dock_title(s, marks, now)
        }
        None => Line::default(),
    };
    let mut block = split.page_block(title);
    let live = app.sessions.dock.pane().is_some();
    let maps = app.keys.maps();
    let hint = match (focused, live) {
        (true, _) => Some(format!(
            " {} back to the list ",
            crate::keymap::key_for(maps.pane, crate::keymap::PaneKey::Release)
        )),
        (false, true) => Some(format!(" {} type here ", focus_key(app))),
        (false, false) => None,
    };
    if let Some(hint) = hint {
        block = block.title_bottom(
            Line::from(Span::styled(hint, Style::default().fg(DIM_TEXT)))
                .alignment(Alignment::Right),
        );
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    app.render.dock_size = (inner.height, inner.width);

    let Some(pane) = app.sessions.dock.pane_mut() else {
        let words = placeholder(session.as_ref(), &app.sessions.dock, &focus_key(app));
        render_placeholder(frame, inner, &words);
        return;
    };
    pane.resize(inner.height, inner.width);
    pane.set_viewport_origin(inner.x, inner.y);
    let Ok(parser) = pane.parser.lock() else {
        return;
    };
    // Only the focused pane shows a cursor: it marks where typing goes.
    let mut cursor = Cursor::default();
    if !focused {
        cursor.hide();
    }
    frame.render_widget(PseudoTerminal::new(parser.screen()).cursor(cursor), inner);
}

/// ` ● title ` in the session's own colours.
fn dock_title(session: &SessionInfo, marks: CardMarks, now: u64) -> Line<'static> {
    let dot = dot_color(&session.state, marks, now);
    let (title, _) = row_title(session, marks, 60);
    Line::from(vec![
        Span::styled(
            format!(" {} ", session_mark(session)),
            Style::default().fg(dot),
        ),
        Span::styled(
            format!("{title} "),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
    ])
}

/// Why the dock has no pane, and what Enter does about it.
/// The key that gives the selected session the keyboard, capitalised to
/// open a sentence.
fn focus_key(app: &App) -> String {
    let focus = crate::app::Command::Sessions(crate::app::SessionsCommand::FocusSelected);
    let key = crate::keymap::key_for(app.keys.maps().sessions, focus);
    let mut chars = key.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => key,
    }
}

fn placeholder(session: Option<&SessionInfo>, dock: &Dock, focus: &str) -> [String; 2] {
    let Some(session) = session else {
        return ["No session selected.".into(), String::new()];
    };
    if session.state == SessionState::Inactive {
        return ["Not running.".into(), format!("{} resumes it.", focus)];
    }
    if session.tmux_session.is_none() {
        return [
            "Running in its own terminal window, outside tmux.".into(),
            format!("{} brings that window forward.", focus),
        ];
    }
    match dock.failure() {
        Some(e) => ["Couldn't attach.".into(), e.to_string()],
        None => ["Attaching…".into(), String::new()],
    }
}

/// The placeholder's two lines, centred in the dock.
fn render_placeholder(frame: &mut Frame, area: Rect, words: &[String; 2]) {
    let lines = vec![
        Line::from(Span::styled(
            words[0].clone(),
            Style::default().fg(Color::Gray),
        )),
        Line::from(Span::styled(
            words[1].clone(),
            Style::default().fg(DIM_TEXT),
        )),
    ];
    let top = area.height.saturating_sub(lines.len() as u16) / 2;
    let body = Rect::new(area.x, area.y + top, area.width, area.height - top);
    frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), body);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::agent::AgentKind;
    use crate::models::ProjectGroup;
    use crate::ui::palette::{selected_row_bg, unfocused_row_bg};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn render(app: &mut App, w: u16, h: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("terminal");
        terminal
            .draw(|f| render_split(f, f.area(), app))
            .expect("render");
        let buf = terminal.backend().buffer();
        (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    // A project's terminals sit below its agents, a blank row between.
    #[test]
    fn a_gap_sets_terminals_off_from_agents() {
        crate::test_util::with_temp_home(|| {
            let session = |id: &str, title: &str, kind: SessionKind| SessionInfo {
                session_id: id.into(),
                title: Some(title.into()),
                kind,
                tmux_session: None,
                ..crate::test_util::session_info()
            };
            let mut app = app_with(session(
                "a-1",
                "Agent",
                SessionKind::Agent(AgentKind::Claude),
            ));
            app.sessions.groups[0]
                .sessions
                .push(session("t-1", "Shell", SessionKind::Terminal));
            let rows = render(&mut app, 120, 6);

            assert!(rows[1].contains("Agent"), "{rows:#?}");
            assert!(rows[2].chars().take(30).all(|c| c == ' '), "{rows:#?}");
            assert!(rows[3].contains("Shell"), "{rows:#?}");
        });
    }

    fn app_with(session: SessionInfo) -> App {
        let mut app = App::new();
        app.sessions.groups = vec![ProjectGroup {
            name: "alpha".into(),
            cwd: "/tmp/alpha".into(),
            sessions: vec![session],
            held: false,
        }];
        app
    }

    #[test]
    fn sidebar_rows_sit_beside_the_dock() {
        crate::test_util::with_temp_home(|| {
            let mut app = app_with(SessionInfo {
                session_id: "a-1".into(),
                title: Some("Fix auth".into()),
                state: SessionState::WaitingForInput,
                tmux_session: None,
                ..crate::test_util::session_info()
            });
            let rows = render(&mut app, 120, 10);

            assert!(rows[0].contains("alpha"), "{}", rows[0]);
            assert!(rows[1].contains("● Fix auth"), "{}", rows[1]);
            // The dock's frame starts right of the sidebar, titled with
            // the selected session, and says why it has no pane.
            let dock: String = rows[0].chars().skip(33).collect();
            assert!(dock.starts_with('╭'), "{}", rows[0]);
            assert!(rows[0].matches("Fix auth").count() == 1, "{}", rows[0]);
            assert!(rows.iter().any(|r| r.contains("outside tmux")), "{rows:#?}");
            // The next attach starts at the dock's inner size.
            assert_eq!(app.render.dock_size, (8, 120 - 32 - 1 - 2));
        });
    }

    // Off by default. Turned on, both rows answer to the mouse.
    #[test]
    fn a_session_says_what_it_is_doing_when_asked_to() {
        crate::test_util::with_temp_home(|| {
            let mut app = app_with(SessionInfo {
                session_id: "a-1".into(),
                title: Some("Fix auth".into()),
                state: SessionState::Background,
                recap: Some("The build runs; then I test it.".into()),
                tmux_session: None,
                ..crate::test_util::session_info()
            });
            let rows = render(&mut app, 120, 6);
            assert!(!rows.iter().any(|r| r.contains("The build")), "{rows:#?}");

            let sidebar = |app: &mut App| -> Vec<String> {
                let mut terminal = Terminal::new(TestBackend::new(120, 6)).expect("terminal");
                terminal
                    .draw(|f| render_sidebar(f, Split::of(f.area(), false), app, true))
                    .expect("render");
                let buf = terminal.backend().buffer();
                (0..6)
                    .map(|y| (0..32).map(|x| buf[(x, y)].symbol()).collect())
                    .collect()
            };
            let rows = sidebar(&mut app);
            assert!(rows[1].contains("● Fix auth"), "{rows:#?}");
            assert!(rows[2].starts_with("   The build runs;"), "{rows:#?}");
            assert_eq!(app.render.split.rows[1], Some((0, 0)));
            assert_eq!(app.render.split.rows[2], Some((0, 0)));

            app.sessions.groups[0].sessions[0].state = SessionState::Idle;
            let rows = sidebar(&mut app);
            assert!(!rows.iter().any(|r| r.contains("The build")), "{rows:#?}");
        });
    }

    #[test]
    fn only_the_selected_name_is_bold() {
        crate::test_util::with_temp_home(|| {
            let session = |id: &str, title: &str| SessionInfo {
                session_id: id.into(),
                title: Some(title.into()),
                state: SessionState::WaitingForInput,
                tmux_session: None,
                ..crate::test_util::session_info()
            };
            let mut app = App::new();
            app.sessions.groups = vec![ProjectGroup {
                name: "alpha".into(),
                cwd: "/tmp/alpha".into(),
                sessions: vec![session("a-1", "Picked"), session("a-2", "Waiting")],
                held: false,
            }];
            let mut terminal = Terminal::new(TestBackend::new(120, 6)).expect("terminal");
            terminal
                .draw(|f| render_split(f, f.area(), &mut app))
                .expect("render");
            let buf = terminal.backend().buffer();
            let bold = |y: u16, first: &str| {
                (0..32)
                    .map(|x| &buf[(x, y)])
                    .find(|c| c.symbol() == first)
                    .expect("title on its row")
                    .modifier
                    .contains(Modifier::BOLD)
            };
            assert!(bold(1, "P"));
            // Needing you is the dot's to say, not the weight's.
            assert!(!bold(2, "W"));
        });
    }

    #[test]
    fn the_handoff_mark_is_the_rows_background() {
        crate::test_util::with_temp_home(|| {
            let session = |id: &str, title: &str| SessionInfo {
                session_id: id.into(),
                title: Some(title.into()),
                tmux_session: None,
                ..crate::test_util::session_info()
            };
            let mut app = App::new();
            app.sessions.groups = vec![ProjectGroup {
                name: "alpha".into(),
                cwd: "/tmp/alpha".into(),
                sessions: vec![session("a-1", "Picked"), session("a-2", "Marked")],
                held: false,
            }];
            app.sessions.handoff = Some(crate::handoff::Handoff {
                session_id: "a-2".into(),
                title: None,
                draft: String::new(),
            });
            let mut terminal = Terminal::new(TestBackend::new(120, 6)).expect("terminal");
            let mut bg = |app: &mut App, y: u16| {
                terminal
                    .draw(|f| render_split(f, f.area(), app))
                    .expect("render");
                terminal.backend().buffer()[(0, y)].bg
            };
            assert_eq!(bg(&mut app, 1), selected_row_bg());
            assert_eq!(bg(&mut app, 2), handoff_row_bg());
            app.sessions.sel_in_group = 1;
            assert_eq!(bg(&mut app, 1), Color::Reset);
            assert_eq!(bg(&mut app, 2), selected_handoff_row_bg());

            // With the keyboard in the dock, the cursor fades.
            app.view = View::Dock;
            assert_eq!(bg(&mut app, 2), unfocused_handoff_row_bg());
            app.sessions.sel_in_group = 0;
            assert_eq!(bg(&mut app, 1), unfocused_row_bg());
        });
    }

    #[test]
    fn task_sessions_sit_flat_in_their_project() {
        crate::test_util::with_temp_home(|| {
            let session = |id: &str, title: &str| SessionInfo {
                session_id: id.into(),
                title: Some(title.into()),
                tmux_session: None,
                ..crate::test_util::session_info()
            };
            let mut app = App::new();
            app.sessions.groups = vec![
                ProjectGroup {
                    name: "alpha".into(),
                    cwd: "/tmp/alpha".into(),
                    sessions: vec![
                        session("a-1", "Plan"),
                        session("a-2", "Build"),
                        session("a-3", "Loose"),
                    ],
                    held: false,
                },
                ProjectGroup {
                    name: "beta".into(),
                    cwd: "/tmp/beta".into(),
                    sessions: vec![session("b-1", "Other")],
                    held: false,
                },
            ];
            for id in ["a-1", "a-2"] {
                app.session_task_links.insert(
                    id.into(),
                    crate::tasks::session_links::SessionTaskLink {
                        task_id: "tk-1".into(),
                        title: "Ship it".into(),
                    },
                );
            }
            let rows: Vec<String> = render(&mut app, 120, 9)
                .into_iter()
                .map(|r| {
                    r.chars()
                        .take(32)
                        .collect::<String>()
                        .trim_end()
                        .to_string()
                })
                .collect();
            let header = |name: &str| {
                let title = format!(" 󰉋 {name} ");
                let rule = "─".repeat(32 - title.chars().count());
                format!("{title}{rule}")
            };
            assert_eq!(
                rows,
                vec![
                    header("alpha").as_str(),
                    " ● Plan",
                    " ● Build",
                    " ● Loose",
                    "",
                    header("beta").as_str(),
                    " ● Other",
                    "",
                    "",
                ]
            );
        });
    }

    #[test]
    fn a_narrow_terminal_drops_the_dock() {
        crate::test_util::with_temp_home(|| {
            let mut app = app_with(SessionInfo {
                session_id: "a-1".into(),
                title: Some("Fix auth".into()),
                ..crate::test_util::session_info()
            });
            let rows = render(&mut app, 60, 6);
            assert!(rows.iter().all(|r| !r.contains("╭")), "{rows:#?}");
        });
    }

    // `[ui].dim_unfocused` is off by default: neither side dims, whichever
    // has the keyboard.
    #[test]
    fn neither_side_dims_by_default() {
        crate::test_util::with_temp_home(|| {
            let mut app = app_with(SessionInfo {
                session_id: "a-1".into(),
                title: Some("Fix auth".into()),
                tmux_session: None,
                ..crate::test_util::session_info()
            });
            let dimmed = |app: &mut App| {
                let mut terminal = Terminal::new(TestBackend::new(120, 6)).expect("terminal");
                terminal
                    .draw(|f| render_split(f, f.area(), app))
                    .expect("render");
                let buf = terminal.backend().buffer();
                let dim = |x: u16| buf[(x, 1)].modifier.contains(Modifier::DIM);
                (dim(3), dim(40))
            };

            assert_eq!(dimmed(&mut app), (false, false));
            app.view = View::Dock;
            assert_eq!(dimmed(&mut app), (false, false));
        });
    }

    // `r` types the new name into the row itself, cursor last; the dock
    // keeps the old name until Enter.
    #[test]
    fn a_rename_is_typed_into_the_row() {
        crate::test_util::with_temp_home(|| {
            let mut app = app_with(SessionInfo {
                session_id: "a-1".into(),
                title: Some("Fix auth".into()),
                tmux_session: None,
                ..crate::test_util::session_info()
            });
            assert!(app.enter_rename_session());
            app.rename_buffer = "Fix login".into();
            let rows = render(&mut app, 120, 10);

            let sidebar: String = rows[1].chars().take(32).collect();
            assert_eq!(sidebar.trim_end(), " ● Fix login▎");
            assert!(rows[0].contains("Fix auth"), "{}", rows[0]);
        });
    }
}
