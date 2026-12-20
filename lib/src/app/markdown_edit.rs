//! Shared Markdown editing for task descriptions and Notes. The register
//! and history belong to the field, not the system clipboard.
use super::TextBuffer;
use crate::keymap::EditorKey as K;
use std::collections::VecDeque;

#[derive(Clone, Debug, Default)]
pub struct MarkdownEdit {
    pub normal: bool,
    pub modal: bool,
    pending: Option<char>,
    register: String,
    linewise: bool,
    undo: VecDeque<TextBuffer>,
    redo: Vec<TextBuffer>,
    typing: bool,
}

impl MarkdownEdit {
    pub fn label(&self) -> &'static str {
        if self.normal {
            "NORMAL · i insert · dd cut · yy yank · p put · u undo"
        } else if self.modal {
            "INSERT · Esc normal"
        } else {
            "Ctrl+O Vim"
        }
    }

    pub fn checkpoint(&mut self, b: &TextBuffer) {
        if self.undo.len() == 100 {
            self.undo.pop_front();
        }
        self.undo.push_back(b.clone());
        self.redo.clear();
        self.typing = false;
    }

    /// Returns false for actions that belong to the surrounding form.
    pub fn handle(&mut self, b: &mut TextBuffer, key: Option<K>, typed: Option<char>) -> bool {
        if typed.is_none() {
            self.typing = false;
            self.pending = None;
        }
        match key {
            Some(K::Normal | K::Close)
                if key == Some(K::Normal) || (self.modal && !self.normal) =>
            {
                self.modal = true;
                if self.normal {
                    return true;
                }
                self.normal = true;
                if !b.text()[..b.cursor()].ends_with('\n') {
                    b.left();
                }
            }
            Some(K::Undo) => {
                if let Some(old) = self.undo.pop_back() {
                    self.redo.push(std::mem::replace(b, old));
                }
            }
            Some(K::Redo) => {
                if let Some(next) = self.redo.pop() {
                    self.undo.push_back(std::mem::replace(b, next));
                }
            }
            Some(K::Newline) => {
                self.checkpoint(b);
                newline(b);
            }
            Some(K::Erase | K::Delete) => {
                self.checkpoint(b);
                if key == Some(K::Erase) {
                    b.backspace()
                } else {
                    b.delete()
                }
            }
            None if typed.is_some() => {
                let c = typed.unwrap();
                if self.normal {
                    self.command(b, c);
                } else {
                    if !self.typing {
                        self.checkpoint(b);
                        self.typing = true;
                    }
                    b.insert(c);
                }
            }
            _ => return false,
        }
        true
    }

    fn command(&mut self, b: &mut TextBuffer, c: char) {
        let prefix = self.pending.take();
        if prefix == Some('g') && c == 'g' {
            b.set_cursor(0);
            return;
        }
        if prefix == Some(c) && matches!(c, 'd' | 'y' | 'c') {
            let (start, end) = line(b);
            self.linewise = true;
            self.register = format!("{}\n", &b.text()[start..end]);
            if c != 'y' {
                self.checkpoint(b);
                let (a, z) = if c == 'c' {
                    self.normal = false;
                    (start, end)
                } else if end < b.text().len() {
                    (start, end + 1)
                } else {
                    (start.saturating_sub(1), end)
                };
                b.replace_range(a..z, "");
                b.home();
            }
            return;
        }
        match c {
            'd' | 'y' | 'c' | 'g' => self.pending = Some(c),
            'h' | 'l' | 'j' | 'k' | '0' | '$' | 'G' | 'w' | 'b' => {
                let at = b.cursor();
                motion(b, c);
                if matches!(prefix, Some('d' | 'y' | 'c')) {
                    let from = at.min(b.cursor());
                    let mut to = at.max(b.cursor());
                    if prefix == Some('c') && c == 'w' {
                        let word = b.text()[from..to].trim_end();
                        if !word.is_empty() {
                            to = from + word.len();
                        }
                    }
                    b.set_cursor(at);
                    self.linewise = false;
                    self.register = b.text()[from..to].to_string();
                    if prefix != Some('y') {
                        self.checkpoint(b);
                        b.replace_range(from..to, "");
                        self.normal = prefix != Some('c');
                    }
                } else if c == '$' && b.cursor() > b.line_start() {
                    b.left();
                }
            }
            'i' | 'a' | 'A' | 'I' | 'o' | 'O' => {
                self.normal = false;
                match c {
                    'a' if !b.text()[b.cursor()..].starts_with('\n') => b.right(),
                    'A' => b.end(),
                    'I' => b.home(),
                    'o' => {
                        self.checkpoint(b);
                        b.end();
                        newline(b);
                    }
                    'O' => {
                        self.checkpoint(b);
                        b.home();
                        b.insert('\n');
                        b.left();
                    }
                    _ => {}
                }
            }
            'x' if b.cursor() < b.line_end() => {
                self.checkpoint(b);
                self.linewise = false;
                self.register = b.text()[b.cursor()..].chars().take(1).collect();
                b.delete();
            }
            'u' => {
                self.handle(b, Some(K::Undo), None);
            }
            'p' | 'P' if !self.register.is_empty() => {
                self.checkpoint(b);
                if !self.linewise {
                    if c == 'p' && b.cursor() < b.line_end() {
                        b.right();
                    }
                    b.insert_str(&self.register);
                    b.left();
                } else if c == 'p' {
                    b.end();
                    b.insert('\n');
                    b.insert_str(self.register.strip_suffix('\n').unwrap());
                    b.home();
                } else {
                    b.home();
                    let at = b.cursor();
                    b.insert_str(&self.register);
                    b.set_cursor(at);
                }
            }
            _ => {}
        }
    }
}

fn motion(b: &mut TextBuffer, c: char) {
    match c {
        'h' if b.cursor() > b.line_start() => b.left(),
        'l' if b.cursor() < b.line_end() => b.right(),
        'j' => {
            b.down();
        }
        'k' => {
            b.up();
        }
        '0' => b.home(),
        '$' => b.end(),
        'G' => {
            b.set_cursor(b.text().len());
            b.home();
        }
        'w' => {
            let mut space = false;
            while let Some(ch) = b.text()[b.cursor()..].chars().next() {
                if space && !ch.is_whitespace() {
                    break;
                }
                space = ch.is_whitespace();
                b.right();
            }
        }
        'b' => {
            let mut word = false;
            while let Some(ch) = b.text()[..b.cursor()].chars().next_back() {
                if word && ch.is_whitespace() {
                    break;
                }
                word = !ch.is_whitespace();
                b.left();
            }
        }
        _ => {}
    }
}

fn line(b: &TextBuffer) -> (usize, usize) {
    (b.line_start(), b.line_end())
}

/// Continue bullets, checklists and quotes; Enter on an empty marker ends it.
fn newline(b: &mut TextBuffer) {
    let (start, end) = line(b);
    let left = &b.text()[start..b.cursor()];
    let body = left.trim_start();
    let indent = &left[..left.len() - body.len()];
    let marker = ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "+ ", "> "]
        .into_iter()
        .find(|s| body.starts_with(s))
        .unwrap_or("");
    if !marker.is_empty() && body == marker && b.cursor() == end {
        b.replace_range(start..end, "");
        return;
    }
    let marker = if marker.starts_with("- [") {
        "- [ ] "
    } else {
        marker
    };
    b.insert_str(&format!("\n{indent}{marker}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn undo_redo_and_word_edits_respect_unicode() {
        let mut b = TextBuffer::new("世界 hello");
        let mut e = MarkdownEdit::default();
        e.handle(&mut b, Some(K::Normal), None);
        for c in "0dw".chars() {
            e.handle(&mut b, None, Some(c));
        }
        assert_eq!(b.text(), "hello");
        e.handle(&mut b, None, Some('u'));
        assert_eq!(b.text(), "世界 hello");
        e.handle(&mut b, Some(K::Redo), None);
        e.handle(&mut b, None, Some('P'));
        assert_eq!(b.text(), "世界 hello");
    }

    #[test]
    fn enter_continues_then_ends_a_checklist() {
        let mut b = TextBuffer::new("  - [x] Done");
        newline(&mut b);
        assert_eq!(b.text(), "  - [x] Done\n  - [ ] ");
        newline(&mut b);
        assert_eq!(b.text(), "  - [x] Done\n");
    }
}
