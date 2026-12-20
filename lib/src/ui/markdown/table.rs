//! Allocate the available cells to content, then wrap each column separately.
use super::*;
use pulldown_cmark::Alignment;

pub(super) type Cell = Vec<Span<'static>>;
pub(super) struct Table {
    pub align: Vec<Alignment>,
    pub rows: Vec<Vec<Cell>>,
}

impl Table {
    pub fn layout(self, width: usize) -> Vec<Line<'static>> {
        let cols = self.align.len();
        if cols == 0 {
            return vec![];
        }
        let mut out = Vec::new();
        let border = |s: String| Span::styled(s, Style::default().fg(separator_fg()));
        // When even two characters per column won't fit, show labelled fields
        // instead of silently dropping the right-hand side of a wide table.
        if width < cols * 5 + 1 {
            for (r, row) in self
                .rows
                .iter()
                .enumerate()
                .skip(usize::from(self.rows.len() > 1))
            {
                if r > 1 {
                    out.push(Line::from(border("─".repeat(width))));
                }
                for (i, cell) in row.iter().enumerate() {
                    let mut spans = self.rows[0].get(i).cloned().unwrap_or_default();
                    if r > 0 {
                        spans.push(Span::raw(": "));
                        spans.extend(cell.iter().cloned());
                    }
                    out.extend(wrap(spans, width, true));
                }
            }
            return out;
        }
        let mut natural = vec![2; cols];
        for row in &self.rows {
            for (w, cell) in natural.iter_mut().zip(row) {
                *w = (*w).max(cell.iter().map(Span::width).sum());
            }
        }
        let budget = width - 3 * cols - 1;
        let mut sizes = vec![2; cols];
        let mut left = budget - cols * 2;
        while left > 0 {
            let before = left;
            for (w, &limit) in sizes.iter_mut().zip(&natural) {
                if *w < limit {
                    *w += 1;
                    left -= 1;
                    if left == 0 {
                        break;
                    }
                }
            }
            if before == left {
                break;
            }
        }
        let rule = |start: &str, mid: &str, end: &str| {
            let body = sizes
                .iter()
                .map(|w| "─".repeat(*w + 2))
                .collect::<Vec<_>>()
                .join(mid);
            Line::from(border(format!("{start}{body}{end}")))
        };
        out.push(rule("┌", "┬", "┐"));
        for (r, mut row) in self.rows.into_iter().enumerate() {
            row.resize_with(cols, Vec::new);
            let cells: Vec<_> = row
                .into_iter()
                .zip(&sizes)
                .map(|(cell, &w)| wrap(cell, w, true))
                .collect();
            for y in 0..cells.iter().map(Vec::len).max().unwrap_or(1) {
                let mut spans = vec![border("│".into())];
                for (i, cell) in cells.iter().enumerate() {
                    let line = cell.get(y).cloned().unwrap_or_default();
                    let pad = sizes[i].saturating_sub(line.width());
                    let before = match self.align[i] {
                        Alignment::Right => pad,
                        Alignment::Center => pad / 2,
                        _ => 0,
                    };
                    spans.push(Span::raw(" ".repeat(before + 1)));
                    spans.extend(line.spans);
                    spans.push(Span::raw(" ".repeat(pad - before + 1)));
                    spans.push(border("│".into()));
                }
                out.push(Line::from(spans));
            }
            if r == 0 {
                out.push(rule("├", "┼", "┤"));
            }
        }
        out.push(rule("└", "┴", "┘"));
        out
    }
}
