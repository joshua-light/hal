//! Helpers shared across the UI:
//!
//! - session state, task status, priority and identity colours; the
//!   spinner frames
//! - popup block, centering geometry, the text cursor, wrapped-row count and
//!   scroll-position label
//! - the title-bar usage and spend lines
//! - model/tool labels, context-window bars, and time, age, token and cost
//!   formatters
//! - one-line row helpers: padding, truncation, the selection stripe
//! - `Cell`, one column of a table row's right-hand cluster

use crate::models;
use crate::models::first_line_truncated;
use crate::models::SessionState;
use crate::spend::Spend;
use crate::tasks::store::{TaskPriority, TaskStatus};
use crate::ui::palette::{backlog_fg, border_type, planning_fg, separator_fg, theme, DOT_IDLE};
use crate::usage::UsageInfo;
use chrono::{DateTime, Local, TimeZone};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};

/// Canonical (icon, accent color) for a task status: the Tasks-board column
/// palette. Every surface that colors a status (board columns, the task-link picker)
/// goes through here so the hues can't drift apart. The display label lives
/// on [`TaskStatus::board_label`].
pub(crate) fn task_status_meta(status: TaskStatus) -> (&'static str, Color) {
    match status {
        TaskStatus::Backlog => ("󰄱", backlog_fg()),
        TaskStatus::Planning => ("󰟶", planning_fg()),
        TaskStatus::Running => ("󰒓", theme().running),
        TaskStatus::Review => ("󱋲", theme().review),
        TaskStatus::Done => ("󰸞", theme().done),
    }
}

/// Badge colour per priority: by default P1 red, P2 yellow, P3 green, P4
/// blue, light variants so the bold badge stays legible on the dark board
/// (`[theme]` may change them). Shared by the
/// Tasks-board chip and the session-card task badge so the hues can't drift.
pub(crate) fn priority_color(p: TaskPriority) -> Color {
    match p {
        TaskPriority::P1 => theme().p1,
        TaskPriority::P2 => theme().p2,
        TaskPriority::P3 => theme().p3,
        TaskPriority::P4 => theme().p4,
    }
}

/// Identity palette for task badges on session cards: hues picked to stay
/// apart from each other and from the state accents (yellow = waiting,
/// green = processing, blue = question) that already color card chrome.
const TASK_COLORS: [Color; 8] = [
    Color::Rgb(255, 160, 122), // salmon
    Color::Rgb(135, 206, 250), // sky blue
    Color::Rgb(221, 160, 221), // plum
    Color::Rgb(152, 251, 152), // pale green
    Color::Rgb(240, 230, 140), // khaki
    Color::Rgb(175, 238, 238), // pale turquoise
    Color::Rgb(255, 182, 193), // light pink
    Color::Rgb(222, 184, 135), // tan
];

/// Stable per-task identity color: FNV-1a over the task id into
/// [`TASK_COLORS`], so every card linked to the same task carries the same
/// hue — across groups, scans, and restarts.
pub(crate) fn task_color(task_id: &str) -> Color {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in task_id.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    TASK_COLORS[(hash % TASK_COLORS.len() as u64) as usize]
}

/// The cursor block every text field draws at its end.
pub(crate) const CURSOR: char = '▎';

/// The name being typed with the cursor after it, fitted to `width` from
/// the front: a name longer than its slot scrolls, so the cursor stays in
/// sight.
pub(crate) fn draft_text(draft: &str, width: usize) -> String {
    let overflow = (draft.chars().count() + 1).saturating_sub(width);
    if overflow == 0 {
        return format!("{draft}{CURSOR}");
    }
    let tail: String = draft.chars().skip(overflow + 1).collect();
    format!("…{tail}{CURSOR}")
}

pub(crate) fn popup_block<'a>(title: impl Into<ratatui::text::Line<'a>>) -> Block<'a> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(border_type())
        .border_style(Style::default().fg(Color::White))
        .title(title)
}

pub(crate) fn centered_rect(area: Rect, ratio: f32) -> Rect {
    let w = (area.width as f32 * ratio) as u16;
    let h = (area.height as f32 * ratio) as u16;
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.y + (area.height.saturating_sub(h)) / 2;
    Rect::new(x, y, w, h)
}

pub(crate) fn centered_fixed(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.y + (area.height.saturating_sub(h)) / 2;
    Rect::new(x, y, w, h)
}

/// Visual rows `lines` occupy when a `Paragraph` with `Wrap { trim: false }`
/// renders them into `width` columns. ratatui scrolls a wrapped paragraph by
/// wrapped rows, not logical lines, so every scroll clamp and jump target must
/// be summed in this unit or the last screenful becomes unreachable.
///
/// Delegates to ratatui's `Paragraph::line_count` (the
/// `unstable-rendered-line-info` feature) so the count is the renderer's own,
/// including word breaks, trailing spaces, tabs and wide chars.
pub(crate) fn wrapped_total_rows(lines: &[Line], width: u16) -> u16 {
    if width == 0 {
        return lines.len().min(u16::MAX as usize) as u16;
    }
    Paragraph::new(Text::from(lines.to_vec()))
        .wrap(Wrap { trim: false })
        .line_count(width)
        .max(lines.len().min(1))
        .min(u16::MAX as usize) as u16
}

pub fn build_usage_line(u: &UsageInfo) -> Line<'static> {
    let mut spans: Vec<Span> = Vec::new();
    let label_style = Style::default().fg(Color::DarkGray);
    let reset_style = Style::default().fg(Color::Rgb(90, 90, 100));
    let sep_style = Style::default().fg(separator_fg());
    // A reading the store could not refresh is still the best number we
    // have; it is shown, but no longer in white.
    let pct_style = if u.health == crate::usage::Health::Ready {
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::DarkGray)
    };

    spans.push(Span::styled(" 5h", label_style));
    if let Some(fmt) = u
        .five_hour_resets_at
        .as_deref()
        .and_then(|s| format_reset(s, "%-l%p"))
    {
        spans.push(Span::styled(format!(" {}", fmt), reset_style));
    }
    spans.push(Span::raw(" "));
    append_bar(&mut spans, u.five_hour_pct, 10);
    spans.push(Span::styled(format!(" {}%", u.five_hour_pct), pct_style));

    spans.push(Span::styled(" │ ", sep_style));

    spans.push(Span::styled("wk", label_style));
    if let Some(fmt) = u
        .seven_day_resets_at
        .as_deref()
        .and_then(|s| format_reset(s, "%a %-l%p"))
    {
        spans.push(Span::styled(format!(" {}", fmt), reset_style));
    }
    spans.push(Span::raw(" "));
    append_bar(&mut spans, u.seven_day_pct, 10);
    spans.push(Span::styled(format!(" {}% ", u.seven_day_pct), pct_style));

    Line::from(spans)
}

/// The week's spend against its budget. Over budget the bar stays full and
/// the dollars keep counting.
pub fn build_spend_line(spend: &Spend, budget_usd: f64) -> Line<'static> {
    let mut spans: Vec<Span> = Vec::new();
    let pct = spend.percent_of(budget_usd).min(100) as u8;
    let usd_style = Style::default()
        .fg(Color::White)
        .add_modifier(Modifier::BOLD);

    spans.push(Span::styled("spend ", Style::default().fg(Color::DarkGray)));
    append_bar(&mut spans, pct, 10);
    spans.push(Span::styled(format!(" ${:.0}", spend.usd()), usd_style));
    spans.push(Span::styled(
        format!("/{:.0} ", budget_usd),
        Style::default().fg(Color::Rgb(90, 90, 100)),
    ));

    Line::from(spans)
}

fn append_bar(spans: &mut Vec<Span<'static>>, pct: u8, width: u16) {
    let pct = pct.min(100);
    let mut filled = (pct as u16 * width) / 100;
    if pct > 0 && filled == 0 {
        filled = 1;
    }
    let empty = width - filled;
    let color = bar_color(pct);
    let filled_s: String = "━".repeat(filled as usize);
    let empty_s: String = "╌".repeat(empty as usize);
    spans.push(Span::styled(filled_s, Style::default().fg(color)));
    spans.push(Span::styled(empty_s, Style::default().fg(color)));
}

fn bar_color(pct: u8) -> Color {
    if pct > 80 {
        theme().usage_high
    } else if pct >= 50 {
        theme().usage_mid
    } else {
        theme().usage_low
    }
}

fn format_reset(iso: &str, fmt: &str) -> Option<String> {
    let dt = DateTime::parse_from_rfc3339(iso).ok()?;
    Some(
        dt.with_timezone(&Local)
            .format(fmt)
            .to_string()
            .to_lowercase(),
    )
}

/// The one glyph every session and agent draws for its state
/// (`[theme].state_dot`). The state lives in its colour alone ([`Dot`]), so
/// a column of dots reads at a glance.
pub(crate) fn state_dot() -> &'static str {
    crate::config::get().theme.file.state_dot.glyph()
}

/// What a [`state_dot`] says, whatever it belongs to: one palette for the
/// Sessions and Agents lists, so a colour means the same thing on
/// every tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dot {
    /// Work under way: white by default, blinking where it is drawn live.
    Working,
    /// The turn is over but something it started still runs: the colour of
    /// work under way, never blinking, since a dev server never ends.
    Background,
    /// Done, or stopped, and waiting for you: green by default.
    Waiting,
    /// Asking you something: blue by default.
    Asking,
    /// It went wrong: red by default.
    Failed,
    /// Nothing to do: dark gray by default.
    Resting,
}

impl Dot {
    pub fn of(state: &SessionState) -> Self {
        match state {
            SessionState::Starting | SessionState::Processing => Dot::Working,
            SessionState::Background => Dot::Background,
            SessionState::WaitingForInput => Dot::Waiting,
            SessionState::Question => Dot::Asking,
            SessionState::Idle | SessionState::Inactive => Dot::Resting,
        }
    }

    /// The colour at `now`: a working dot blinks.
    pub fn color(self, now: u64) -> Color {
        match self {
            Dot::Working => working_blink(now),
            other => other.steady(),
        }
    }

    /// The colour where nothing blinks: a border, a count.
    pub fn steady(self) -> Color {
        let t = theme();
        match self {
            Dot::Working | Dot::Background => t.working,
            Dot::Waiting => t.waiting,
            Dot::Asking => t.asking,
            Dot::Failed => t.failed,
            Dot::Resting => t.resting,
        }
    }

    /// The dot an agent draws: steady, so a running one is plain
    /// white rather than half the time the gray of a resting one.
    pub fn span(self) -> Span<'static> {
        Span::styled(state_dot(), Style::default().fg(self.steady()))
    }
}

/// A session state's [`Dot`] colour, unblinking.
pub(crate) fn state_color(state: &SessionState) -> Color {
    Dot::of(state).steady()
}

/// A working dot's colour at `now`: the working colour and light gray in
/// turn, half a second each — both brighter than a resting dot. The draw
/// loop's clock tick repaints at that rate. `[theme].blink = false` holds
/// it on the working colour.
pub(crate) fn working_blink(now: u64) -> Color {
    if !crate::config::get().theme.file.blink || (now / 500).is_multiple_of(2) {
        theme().working
    } else {
        DOT_IDLE
    }
}

/// Braille spinner for work in flight: a Processing session or a ticking
/// agent. The frame derives from wall-clock time, so it advances
/// on every repaint: at least once a second from the clock tick, faster
/// while scan events stream in. Motion is the point: a turning glyph reads
/// as alive where a static one reads as ambient. `[theme].spinner` picks
/// the frames.
pub(crate) fn spinner_frame(now: u64) -> &'static str {
    let frames = crate::config::get().theme.file.spinner.frames();
    frames[((now / 120) % frames.len() as u64) as usize]
}

/// Snowflake marking a cold prompt cache (see
/// [`crate::models::SessionInfo::cache_cold`]): the session's next turn
/// re-ingests everything anyway, so restarting it is free. Rendered in
/// [`crate::ui::palette::cold_fg()`] wherever the surrounding style allows.
pub(crate) const COLD_CACHE_ICON: &str = "󰜗";

pub(crate) fn short_model(model: &str) -> &str {
    model.strip_prefix("claude-").unwrap_or(model)
}

/// Tool names for the card HUD: strip MCP-server prefixes and cap at 18 chars
/// so long names like `mcp__claude_ai_Notion__notion-search` fit in narrow
/// cards.
fn short_tool(tool: &str) -> String {
    // `mcp__<server>__<name>` → just the name (the leaf is what's distinctive).
    let leaf = crate::models::mcp_leaf(tool);
    let chars: Vec<char> = leaf.chars().collect();
    if chars.len() <= 18 {
        return leaf.to_string();
    }
    let mut s: String = chars.into_iter().take(17).collect();
    s.push('…');
    s
}

/// Render the in-flight tool as `󰖷 Bash: cargo build` when a hint is
/// available, or just `󰖷 Bash` otherwise. The hint is truncated so the
/// whole label fits on a card activity row `inner_w` columns wide.
pub(crate) fn format_tool_label(tool: &crate::conversation::CurrentTool, inner_w: usize) -> String {
    let name = short_tool(&tool.name);
    let Some(hint) = tool.hint.as_deref().filter(|h| !h.is_empty()) else {
        return format!("󰖷 {}", name);
    };
    // Reserve: icon (2) + space (1) + name + ": " (2).
    let prefix_cols = 2 + 1 + name.chars().count() + 2;
    let budget = inner_w.saturating_sub(prefix_cols);
    let hint_short = models::first_line_truncated(hint, budget.max(6));
    format!("󰖷 {}: {}", name, hint_short)
}

/// Effective context-window size in tokens. The JSONL `model` field is the
/// bare id (`claude-opus-4-7`) and never carries the `[1m]` / `-1m` suffix
/// even when a session is running on the 1M-context variant, so we infer:
/// Opus 4.7+ defaults to 1M; explicit `[1m]` / `-1m` markers force 1M; all
/// other models fall back to the standard 200k window.
pub(crate) fn context_window_size(model: &str) -> u64 {
    let m = model.to_ascii_lowercase();
    if m.contains("[1m]") || m.contains("-1m") || m.contains("opus-4-7") {
        1_000_000
    } else {
        200_000
    }
}

/// Color ramp for context utilization: green → yellow → orange → red.
pub(crate) fn ctx_color(pct: u8) -> Color {
    if pct >= 90 {
        Color::Rgb(220, 120, 120)
    } else if pct >= 70 {
        Color::Rgb(220, 200, 120)
    } else if pct >= 40 {
        Color::Rgb(180, 200, 140)
    } else {
        Color::Rgb(120, 180, 200)
    }
}

/// Build a unicode bar of `width` columns filled to `pct` (0..=100), drawn
/// with thin line glyphs (`━━━╌╌╌`) to match the title-bar usage bars.
pub(crate) fn ctx_bar(pct: u8, width: usize) -> Vec<Span<'static>> {
    if width == 0 {
        return Vec::new();
    }
    let pct = pct.min(100) as usize;
    let filled = (pct * width + 50) / 100; // round to nearest column
    let color = ctx_color(pct as u8);
    let mut out = Vec::with_capacity(2);
    out.push(Span::styled("━".repeat(filled), Style::default().fg(color)));
    if filled < width {
        out.push(Span::styled(
            "╌".repeat(width - filled),
            Style::default().fg(Color::Rgb(50, 50, 65)),
        ));
    }
    out
}

pub(crate) fn format_time(timestamp_ms: u64) -> String {
    let secs = (timestamp_ms / 1000) as i64;
    match Local.timestamp_opt(secs, 0) {
        chrono::LocalResult::Single(dt) => dt.format("%l:%M %p").to_string(),
        _ => "??:??".to_string(),
    }
}

pub(crate) fn format_datetime(timestamp_ms: u64) -> String {
    let secs = (timestamp_ms / 1000) as i64;
    match Local.timestamp_opt(secs, 0) {
        chrono::LocalResult::Single(dt) => dt.format("%b %d %l:%M %p").to_string(),
        _ => "unknown".to_string(),
    }
}

pub(crate) fn format_elapsed(now: u64, from_ms: u64) -> String {
    let secs = now.saturating_sub(from_ms) / 1000;
    format_duration_secs(secs)
}

pub(crate) fn format_duration_secs(secs: u64) -> String {
    if secs < 60 {
        format!("{}s", secs)
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86400 {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        if m == 0 {
            format!("{}h", h)
        } else {
            format!("{}h {}m", h, m)
        }
    } else {
        let d = secs / 86400;
        let h = (secs % 86400) / 3600;
        if h == 0 {
            format!("{}d", d)
        } else {
            format!("{}d {}h", d, h)
        }
    }
}

pub(crate) fn format_tokens(count: u64) -> String {
    if count >= 1_000_000 {
        format!("{:.1}M", count as f64 / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}k", count as f64 / 1_000.0)
    } else {
        format!("{}", count)
    }
}

pub(crate) fn fmt_cost(c: f64) -> String {
    if c >= 100.0 {
        format!("${:.0}", c)
    } else if c >= 10.0 {
        format!("${:.1}", c)
    } else {
        format!("${:.2}", c)
    }
}

/// Compact age of `at` relative to `now`, both unix seconds: `45s`, `3m`,
/// `2h`, `5d`. A timestamp in the future reads as `0s`.
pub(crate) fn age(now: i64, at: i64) -> String {
    models::relative_age_short((now - at).max(0) as u64)
}

/// Cut spans so the line never wraps.
pub(crate) fn truncate_line(line: Line<'_>, width: usize) -> Line<'_> {
    let mut used = 0;
    let mut spans = Vec::new();
    for span in line.spans {
        let w = span.content.chars().count();
        if used + w <= width {
            used += w;
            spans.push(span);
        } else {
            let room = width.saturating_sub(used);
            if room > 1 {
                let s: String = span.content.chars().take(room - 1).collect();
                spans.push(Span::styled(format!("{}…", s), span.style));
            }
            break;
        }
    }
    Line::from(spans)
}

/// `s`'s first line, truncated or right-padded to exactly `w` chars.
pub(crate) fn pad(s: &str, w: usize) -> String {
    let s = first_line_truncated(s, w);
    let n = s.chars().count();
    format!("{}{}", s, " ".repeat(w.saturating_sub(n)))
}

/// `s` left-padded to `w` chars; a longer `s` is kept whole.
pub(crate) fn pad_left(s: &str, w: usize) -> String {
    let n = s.chars().count();
    format!("{}{}", " ".repeat(w.saturating_sub(n)), s)
}

/// ` 3/40 `: the 1-based position of `scroll` among `total` rows, clamped to
/// the last row, for a scrollable view's corner.
pub(crate) fn scroll_position(scroll: u16, total: u16) -> String {
    format!(
        " {}/{} ",
        (scroll as usize).min(total.saturating_sub(1) as usize) + 1,
        total
    )
}

/// First cell of a selectable one-line row: a white bar when selected, a
/// blank otherwise, so selected and plain rows stay aligned.
pub(crate) fn selection_stripe(selected: bool) -> Span<'static> {
    if selected {
        Span::styled("▌", Style::default().fg(Color::White))
    } else {
        Span::raw(" ")
    }
}

/// Gap between two columns of a table row's right-hand cluster.
pub(crate) const COL_SEP: usize = 2;

/// One column of a table row's right-hand cluster, padded to `target`
/// advance columns so values line up vertically across rows. A blank cell
/// (`text.is_empty()`) still occupies its column — that is what keeps the
/// rows a table rather than a ragged list.
pub(crate) struct Cell {
    pub text: String,
    pub target: usize,
    pub style: Style,
    pub right_align: bool,
}

impl Cell {
    pub fn push_spans(self, spans: &mut Vec<Span<'static>>) {
        spans.push(Span::raw(" ".repeat(COL_SEP)));
        let pad = self.target.saturating_sub(self.text.chars().count());
        if self.right_align {
            spans.push(Span::raw(" ".repeat(pad)));
            spans.push(Span::styled(self.text, self.style));
        } else {
            spans.push(Span::styled(self.text, self.style));
            spans.push(Span::raw(" ".repeat(pad)));
        }
    }
}

#[cfg(test)]
pub(crate) fn buffer_to_string(buf: &ratatui::buffer::Buffer) -> String {
    let mut out = String::new();
    for y in 0..buf.area().height {
        for x in 0..buf.area().width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod wrapped_rows_tests {
    use super::wrapped_total_rows;
    use ratatui::text::{Line, Span};

    fn rows(s: &str, w: u16) -> usize {
        wrapped_total_rows(&[Line::from(Span::raw(s.to_string()))], w) as usize
    }

    #[test]
    fn empty_and_short_lines_are_one_row() {
        assert_eq!(rows("", 10), 1);
        assert_eq!(rows("hello", 10), 1);
        assert_eq!(rows("hello", 5), 1); // exactly fills one row
    }

    #[test]
    fn breaks_on_word_boundaries() {
        assert_eq!(rows("the quick brown fox", 9), 2);
        assert_eq!(rows("hello world", 5), 2);
    }

    #[test]
    fn hard_splits_a_word_wider_than_the_row() {
        assert_eq!(rows("abcdefgh", 3), 3); // abc/def/gh
    }

    #[test]
    fn zero_width_never_divides_by_zero() {
        assert_eq!(rows("abc", 0), 1); // degenerate area; renderer shows nothing
    }

    // Shapes where a naive char-count wrap disagrees with the renderer. These
    // pin the renderer's behaviour so a reimplementation cannot drift from it.
    #[test]
    fn matches_renderer_on_divergent_shapes() {
        // Leading whitespace before an overflowing token: WordWrapper packs
        // the whitespace + word-head onto the first row.
        assert_eq!(rows(" leading", 4), 2);
        // Trailing space at exact row boundary is dropped, not wrapped.
        assert_eq!(rows("aaaa ", 4), 1);
        // Wide chars (CJK, emoji) occupy two columns each.
        assert_eq!(rows("日本語のテキスト", 8), 2);
        assert_eq!(rows("emoji 🚀🚀🚀 line", 8), 3);
    }

    #[test]
    fn spans_concatenate_and_lines_sum() {
        // Two spans concatenate into one logical line for wrap purposes.
        let wide = Line::from(vec![Span::raw("the quick "), Span::raw("brown fox")]);
        assert_eq!(wrapped_total_rows(&[wide], 9), 2);

        let lines = vec![
            Line::from(Span::raw("short")),           // 1 row
            Line::from(Span::raw("the quick brown")), // 2 rows at width 9
        ];
        assert_eq!(wrapped_total_rows(&lines, 9), 3);
    }
}

#[cfg(test)]
mod format_tests {
    use super::age;

    const NOW: i64 = 1_800_000_000;

    #[test]
    fn ages_are_compact() {
        assert_eq!(age(NOW, NOW - 5), "5s");
        assert_eq!(age(NOW, NOW - 600), "10m");
        assert_eq!(age(NOW, NOW - 7200), "2h");
        assert_eq!(age(NOW, NOW - 200_000), "2d");
        assert_eq!(age(NOW, NOW + 50), "0s");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Lit like work, still like a stop: only the blink tells a session whose
    // command runs from one that works, and only the colour from one that waits.
    #[test]
    fn a_background_dot_is_the_working_colour_and_never_blinks() {
        let at = |state, now| Dot::of(&state).color(now);
        for now in [0, 500] {
            assert_eq!(at(SessionState::Background, now), theme().working);
        }
        assert_ne!(
            at(SessionState::Processing, 0),
            at(SessionState::Processing, 500)
        );
        assert_ne!(theme().working, theme().waiting);
    }

    #[test]
    fn a_long_draft_scrolls_to_keep_the_cursor_in_sight() {
        assert_eq!(draft_text("abc", 5), "abc▎");
        assert_eq!(draft_text("abcd", 5), "abcd▎");
        assert_eq!(draft_text("abcdef", 5), "…def▎");
    }
}
