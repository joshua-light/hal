//! Shared yes/no confirmations for sessions, tasks and notes.

use crate::app::App;
use crate::ui::common::{centered_fixed, popup_block};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph, Wrap};
use ratatui::Frame;

pub(crate) fn render_confirm_close(frame: &mut Frame, area: Rect, app: &App) {
    let Some(pending) = app.pending_close.as_ref() else {
        return;
    };
    render_confirm(
        frame,
        area,
        app.keys,
        " Close terminal? ",
        pending.display.clone(),
        "Closes the OS terminal window hosting this session when the platform can resolve it. The tmux session may survive.",
    );
}

pub(crate) fn render_confirm_delete_task(frame: &mut Frame, area: Rect, app: &App) {
    let Some(t) = app
        .tasks
        .pending_delete
        .as_deref()
        .and_then(|id| app.tasks.board.get(id))
    else {
        return;
    };
    let consequence = match t.tmux.as_deref() {
        Some(_) => {
            "The card goes to the archive and u brings it back. Its agent session keeps running."
        }
        None => "The card goes to the archive and u brings it back.",
    };
    render_confirm(
        frame,
        area,
        app.keys,
        " Delete task? ",
        t.name(),
        consequence,
    );
}

/// A red-framed yes/no dialog: what it acts on, then what happens.
pub(crate) fn render_confirm(
    frame: &mut Frame,
    area: Rect,
    keys: crate::keymap::Scheme,
    title: &'static str,
    display: String,
    consequence: &str,
) {
    let action_color = Color::Red;
    let popup = centered_fixed(area, 76, 8);
    frame.render_widget(Clear, popup);

    let block = popup_block(Span::styled(
        title,
        Style::default()
            .fg(action_color)
            .add_modifier(Modifier::BOLD),
    ))
    .border_style(Style::default().fg(action_color))
    .title_bottom(Span::styled(
        format!(
            " {} ",
            crate::keymap::hints_with(keys.maps().confirm_close, " · ", |_| {
                crate::keymap::Hint::Keep
            })
        ),
        Style::default().fg(Color::DarkGray),
    ));

    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let lines = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                display,
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(consequence, Style::default().fg(Color::Rgb(170, 170, 185))),
        ]),
    ];

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}
