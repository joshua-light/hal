//! The Notes tab: an outline, a reader, and a Markdown editor. Keep the
//! picker separate so opening a link picker never replaces the active draft.
mod cards;
mod reader;
mod store;
pub mod sync;
use super::{markdown_edit::MarkdownEdit, App, TextBuffer};
use crate::keymap::{self, EditorKey as E, FilterKey as F, NotesKey as N, Scheme};
pub(crate) use cards::Cards;
use cards::Completion;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use reader::{Action, Reader};
use std::{
    collections::{HashMap, HashSet},
    io,
};
use store::{Library, Page};
pub(crate) use store::{PAGE_ICON, TRASH_DAYS};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Prompt {
    New,
    Child,
    Rename,
    Icon,
    Find,
    Move,
    Link,
    Links,
    Contents,
    Sections,
    Checklist,
    Tags,
    Archive,
    Restore,
    Discard,
}
impl Prompt {
    pub fn title(self) -> &'static str {
        match self {
            Self::New => "New page",
            Self::Child => "New subpage",
            Self::Rename => "Rename",
            Self::Icon => "Choose an icon",
            Self::Find => "Find in notes",
            Self::Move => "Move under…",
            Self::Link => "Insert link",
            Self::Contents => "Contents",
            Self::Sections => "Fold / unfold section",
            Self::Checklist => "Toggle checkbox",
            Self::Tags => "Tags across notes",
            Self::Links => "Links & backlinks",
            Self::Archive => "Move to Trash?",
            Self::Restore => "Trash · restore a branch",
            Self::Discard => "Discard unsaved changes?",
        }
    }
    pub fn list(self) -> bool {
        matches!(
            self,
            Self::Icon
                | Self::Find
                | Self::Move
                | Self::Link
                | Self::Links
                | Self::Restore
                | Self::Contents
                | Self::Sections
                | Self::Checklist
                | Self::Tags
        )
    }
    pub fn confirm(self) -> bool {
        matches!(self, Self::Archive | Self::Discard)
    }
    /// Typed into the outline row itself, not a popup.
    pub fn inline(self) -> bool {
        matches!(self, Self::New | Self::Child | Self::Rename)
    }
}

pub(crate) struct Picker {
    pub kind: Prompt,
    pub input: String,
    pub rows: Vec<(Option<usize>, String)>,
    actions: Vec<(Action, String)>,
    pub selected: usize,
}

pub(crate) enum EditRow {
    Raw(usize),
    Rendered(usize),
}

pub(crate) struct Draft {
    pub hit_rows: Vec<EditRow>,
    pub buffer: TextBuffer,
    pub edit: MarkdownEdit,
    pub completion: Option<Completion>,
    pub top: usize,
}

#[derive(Default)]
pub struct Notes {
    pub(crate) library: Library,
    pub(crate) cards: Cards,
    pub(crate) selected: usize,
    pub(crate) collapsed: HashSet<usize>,
    /// (page index, depth, has children), in visible order.
    pub(crate) tree: Vec<(usize, usize, bool)>,
    pub(crate) draft: Option<Draft>,
    pub(crate) preview: bool,
    pub(crate) picker: Option<Picker>,
    pub(crate) scroll: usize,
    pub(crate) reader: Reader,
    pub(crate) tree_top: usize,
    pub(crate) tree_area: Rect,
    pub(crate) body_area: Rect,
    pub external_edit: bool,
    pub(crate) sync_status: Option<String>,
}

impl App {
    /// Card names are part of the page: redraw it when they change.
    pub(super) fn refresh_note_cards(&mut self) {
        let cards = Cards::of(self.tasks.board.tasks());
        if cards != self.notes.cards {
            self.notes.cards = cards;
            self.notes.reader.rows.clear();
        }
    }
    pub fn notes_key(&mut self, key: KeyEvent) {
        self.refresh_note_cards();
        if let Err(err) = self.notes.handle(self.keys, key) {
            self.set_error(format!("Notes: {err}"));
        }
        if let Some(target) = self.notes.reader.external.take() {
            self.queued_effects
                .push(super::Effect::OpenExternal { target });
        }
        if let Some(id) = self.notes.reader.card.take() {
            self.open_task(&id);
        }
    }
}

fn printable(key: KeyEvent) -> Option<char> {
    match key.code {
        KeyCode::Char(c)
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
                && !c.is_control() =>
        {
            Some(c)
        }
        _ => None,
    }
}

impl Notes {
    pub fn modal(&self) -> bool {
        self.picker.is_some() || self.draft.is_some()
    }
    pub(crate) fn confirming(&self) -> bool {
        self.picker.as_ref().is_some_and(|p| p.kind.confirm())
    }
    /// The title being typed into the outline, for a new page or a rename.
    pub(crate) fn naming(&self) -> Option<&Picker> {
        self.picker.as_ref().filter(|p| p.kind.inline())
    }
    /// Where the page being created will appear: its outline row and depth.
    /// It joins the notebook on Enter, as the last of its siblings.
    pub(crate) fn new_row(&self) -> Option<(usize, usize)> {
        match self.naming()?.kind {
            Prompt::New => Some((self.tree.len(), 0)),
            Prompt::Child => {
                let at = self.position();
                let depth = self.tree[at].1;
                let below = &self.tree[at + 1..];
                let branch = below.iter().take_while(|r| r.1 > depth).count();
                Some((at + 1 + branch, depth + 1))
            }
            _ => None,
        }
    }
    pub(crate) fn hints(&self, scheme: Scheme) -> String {
        if self.confirming() {
            return keymap::hints(scheme.maps().confirm_close);
        }
        if let Some(p) = self.naming() {
            return format!("{}   Enter apply   Esc cancel", p.kind.title());
        }
        if self.picker.is_some() {
            return "Enter apply   Esc cancel   ↑↓ select".into();
        }
        let Some(d) = &self.draft else {
            return String::new();
        };
        let key = |k| keymap::key_for(scheme.maps().note_editor, k);
        if d.completion.is_some() {
            return format!(
                "{} link task   {} {} select   {} dismiss",
                key(E::NextField),
                key(E::Up),
                key(E::Down),
                key(E::Close)
            );
        }
        let mode = if d.edit.normal { "NORMAL" } else { "INSERT" };
        let esc = if d.edit.normal {
            "save & back"
        } else {
            "normal"
        };
        format!(
            "{mode}   {} {esc}   {} save & back   {} link   {} preview   {} $EDITOR   {} discard",
            key(E::Close),
            keymap::keys_for(scheme.maps().note_editor, E::Save),
            key(E::Link),
            key(E::Preview),
            key(E::External),
            key(E::Discard)
        )
    }
    pub(super) fn reload(&mut self) -> io::Result<()> {
        let root = crate::platform::paths::hal_home()
            .ok_or_else(|| io::Error::other("no HAL home"))?
            .join("notes");
        let next = Library::load(root)?;
        let keep = self
            .library
            .pages
            .get(self.selected)
            .and_then(|p| next.index(&p.id));
        self.collapsed = self
            .collapsed
            .iter()
            .filter_map(|&i| next.index(&self.library.pages[i].id))
            .collect();
        self.library = next;
        if let Some(i) = keep {
            for parent in self.library.ancestors(i) {
                self.collapsed.remove(&parent);
            }
        }
        self.rebuild();
        self.select(
            keep.filter(|&i| !self.library.pages[i].archived)
                .or_else(|| self.tree.first().map(|r| r.0))
                .unwrap_or(0),
        );
        Ok(())
    }
    fn rebuild(&mut self) {
        let mut children: HashMap<Option<&str>, Vec<usize>> = HashMap::new();
        for (i, p) in self.library.pages.iter().enumerate().rev() {
            if !p.archived {
                children.entry(p.parent.as_deref()).or_default().push(i);
            }
        }
        self.tree.clear();
        let mut stack: Vec<_> = children
            .remove(&None)
            .unwrap_or_default()
            .into_iter()
            .map(|i| (i, 0))
            .collect();
        while let Some((i, depth)) = stack.pop() {
            let kids = children
                .remove(&Some(self.library.pages[i].id.as_str()))
                .unwrap_or_default();
            self.tree.push((i, depth, !kids.is_empty()));
            if !self.collapsed.contains(&i) {
                stack.extend(kids.into_iter().map(|j| (j, depth + 1)));
            }
        }
    }
    pub(crate) fn position(&self) -> usize {
        self.tree
            .iter()
            .position(|r| r.0 == self.selected)
            .unwrap_or(0)
    }
    fn select(&mut self, i: usize) {
        self.selected = i;
        self.reader.reset();
        self.scroll = 0;
    }
    fn reveal(&mut self, i: usize) {
        for parent in self.library.ancestors(i) {
            self.collapsed.remove(&parent);
        }
        self.rebuild();
        self.select(i);
    }
    fn step(&mut self, delta: isize) {
        if let Some(&(i, ..)) = self.tree.get(self.position().saturating_add_signed(delta)) {
            self.select(i);
        }
    }
    fn start(&mut self) {
        let mut edit = MarkdownEdit::default();
        edit.modal = true;
        let mut buffer = TextBuffer::new(&self.library.bodies[self.selected]);
        if let Some(at) = self
            .reader
            .target
            .or_else(|| self.reader.offsets.get(self.scroll).copied())
            .filter(|_| {
                self.scroll > 0
                    || self.reader.target.is_some()
                    || self.reader.offsets.len() > self.body_area.height as usize
            })
        {
            buffer.set_cursor(at);
        }
        let top = TextBuffer::cursor_row(
            &buffer.rows(self.body_area.width as usize, true),
            buffer.cursor(),
        )
        .saturating_sub(2);
        self.draft = Some(Draft {
            buffer,
            edit,
            completion: None,
            top,
            hit_rows: Vec::new(),
        });
    }
    pub fn external_text(&self) -> Option<&str> {
        self.draft.as_ref().map(|d| d.buffer.text())
    }
    pub fn apply_external(&mut self, text: &str) {
        if let Some(d) = &mut self.draft {
            d.completion = None;
            d.edit.checkpoint(&d.buffer);
            d.buffer = TextBuffer::new(text);
        }
    }
    fn handle(&mut self, scheme: Scheme, key: KeyEvent) -> io::Result<()> {
        let maps = scheme.maps();
        if self.confirming() {
            match keymap::resolve(maps.confirm_close, &key) {
                Some(keymap::ConfirmKey::Yes) => return self.confirm(),
                Some(keymap::ConfirmKey::No) => self.picker = None,
                None => {}
            }
            return Ok(());
        }
        if self.picker.is_some() {
            return self.picker_key(keymap::resolve(maps.session_finder, &key), printable(key));
        }
        if let Some(d) = &mut self.draft {
            let action = keymap::resolve(maps.note_editor, &key);
            let typed = printable(key);
            if d.complete(action) {
                return Ok(());
            }
            if d.edit.handle(&mut d.buffer, action, typed) {
                let typing = action.is_none() && typed.is_some() || action == Some(E::Erase);
                if typing && !d.edit.normal {
                    d.suggest(&self.cards);
                }
                return Ok(());
            }
            let b = &mut d.buffer;
            match action {
                Some(E::Save | E::Close) => self.save()?,
                Some(E::External) => self.external_edit = true,
                Some(E::Preview) => {
                    self.preview = !self.preview;
                    d.hit_rows.clear();
                }
                Some(E::Link) => self.prompt(Prompt::Link),
                Some(E::Discard) => self.prompt(Prompt::Discard),
                Some(E::Left) => b.left(),
                Some(E::Right) => b.right(),
                Some(E::Home) => b.home(),
                Some(E::End) => b.end(),
                Some(E::Up) => {
                    b.up();
                }
                Some(E::Down) => {
                    b.down();
                }
                Some(E::PageUp) => {
                    for _ in 0..10 {
                        b.up();
                    }
                }
                Some(E::PageDown) => {
                    for _ in 0..10 {
                        b.down();
                    }
                }
                Some(E::NextField) => {
                    d.edit.checkpoint(b);
                    b.insert_str("    ");
                }
                _ => {}
            }
            return Ok(());
        }
        let Some(k) = keymap::resolve(maps.notes, &key) else {
            return Ok(());
        };
        let i = self.selected;
        match k {
            N::New => self.prompt(Prompt::New),
            N::Restore => self.prompt(Prompt::Restore),
            N::Reload => {
                self.reload()?;
                self.library.dirty = true;
            }
            _ if self.tree.is_empty() => {}
            N::Child => self.prompt(Prompt::Child),
            N::Edit => self.start(),
            N::Rename => self.prompt(Prompt::Rename),
            N::Icon => self.prompt(Prompt::Icon),
            N::Move => self.prompt(Prompt::Move),
            N::Find => self.prompt(Prompt::Find),
            N::Back => self.history(false),
            N::Forward => self.history(true),
            N::Contents => self.prompt(Prompt::Contents),
            N::Sections => self.prompt(Prompt::Sections),
            N::Checklist => self.prompt(Prompt::Checklist),
            N::Tags => self.prompt(Prompt::Tags),
            N::Links => self.prompt(Prompt::Links),
            N::Archive => self.prompt(Prompt::Archive),
            N::Up => self.step(-1),
            N::Down => self.step(1),
            N::Earlier | N::Later => {
                if let Some(j) = self.library.reorder(i, k == N::Earlier)? {
                    let a = self.collapsed.remove(&i);
                    let b = self.collapsed.remove(&j);
                    if a {
                        self.collapsed.insert(j);
                    }
                    if b {
                        self.collapsed.insert(i);
                    }
                    self.reveal(j);
                }
            }
            N::Fold => {
                if self.tree[self.position()].2 && self.collapsed.insert(i) {
                    self.rebuild();
                } else if let Some(parent) = self.library.parent(i) {
                    self.select(parent);
                }
            }
            N::Expand => {
                if self.collapsed.remove(&i) {
                    self.rebuild();
                } else if self.tree[self.position()].2 {
                    self.step(1);
                }
            }
            N::PageDown => self.scroll = self.scroll.saturating_add(self.body_area.height as usize),
            N::PageUp => self.scroll = self.scroll.saturating_sub(self.body_area.height as usize),
        }
        Ok(())
    }
    fn prompt(&mut self, kind: Prompt) {
        let input = if kind == Prompt::Rename {
            self.library.pages[self.selected].title.clone()
        } else {
            String::new()
        };
        self.picker = Some(Picker {
            kind,
            input,
            rows: vec![],
            actions: self.choices(kind),
            selected: 0,
        });
        self.filter();
    }
    fn filter(&mut self) {
        let Some(p) = &mut self.picker else { return };
        if !p.kind.list() {
            return;
        }
        p.rows.clear();
        p.selected = 0;
        let q = p.input.trim().to_lowercase();
        if matches!(
            p.kind,
            Prompt::Links | Prompt::Contents | Prompt::Sections | Prompt::Checklist | Prompt::Tags
        ) {
            p.rows.extend(
                p.actions
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, label))| label.to_lowercase().contains(&q))
                    .map(|(idx, (_, label))| (Some(idx), label.clone())),
            );
            return;
        }
        if p.kind == Prompt::Icon {
            // Material Design glyph names and codepoints from Nerd Fonts v3.
            p.rows.extend(
                include_str!("material.txt")
                    .lines()
                    .filter(|s| q.split_whitespace().all(|word| s.contains(word)))
                    .map(|s| (None, s.to_string())),
            );
            return;
        }
        let lib = &self.library;
        let i = self.selected;
        if p.kind == Prompt::Restore {
            p.rows = lib.trash_rows(&q, crate::persist::now_unix_secs());
            return;
        }
        if p.kind == Prompt::Move && "root".contains(&q) {
            p.rows.push((None, "󰉋  Root".into()));
        }
        for (j, page) in lib.pages.iter().enumerate() {
            if page.archived {
                continue;
            }
            if i == j && p.kind != Prompt::Find {
                continue;
            }
            if p.kind == Prompt::Move && lib.ancestors(j).any(|at| at == i) {
                continue;
            }
            let path = lib.path(j);
            if path.to_lowercase().contains(&q)
                || (p.kind == Prompt::Find && lib.bodies[j].to_lowercase().contains(&q))
            {
                p.rows.push((Some(j), format!("{}  {path}", page.icon)));
            }
        }
    }
    fn picker_key(&mut self, action: Option<F>, text: Option<char>) -> io::Result<()> {
        let p = self.picker.as_mut().unwrap();
        match action {
            Some(F::Cancel) => self.picker = None,
            Some(F::Up) => p.selected = p.selected.saturating_sub(1),
            Some(F::Down) => p.selected = (p.selected + 1).min(p.rows.len().saturating_sub(1)),
            Some(F::Confirm) => return self.confirm(),
            Some(F::Erase) => {
                p.input.pop();
                self.filter();
            }
            None if text.is_some() => {
                p.input.push(text.unwrap());
                self.filter();
            }
            _ => {}
        }
        Ok(())
    }
    fn confirm(&mut self) -> io::Result<()> {
        let p = self.picker.as_ref().unwrap();
        let choice = p.rows.get(p.selected);
        if p.kind.list() && choice.is_none() {
            return Ok(());
        }
        let target = choice.and_then(|r| r.0);
        let i = self.selected;
        let title = p.input.trim();
        match p.kind {
            Prompt::New | Prompt::Child | Prompt::Rename if title.is_empty() => {
                return Err(io::Error::other("give the page a title"))
            }
            Prompt::New | Prompt::Child => {
                let parent = (p.kind == Prompt::Child).then(|| self.library.pages[i].id.clone());
                let index = self.library.pages.len();
                self.library
                    .update(index, Page::new(title.to_string(), parent))?;
                self.reveal(index);
                self.start();
            }
            Prompt::Find => self.follow(Action::Jump(target.unwrap(), 0))?,
            Prompt::Links
            | Prompt::Contents
            | Prompt::Sections
            | Prompt::Checklist
            | Prompt::Tags => self.follow(p.actions[target.unwrap()].0.clone())?,
            Prompt::Link => {
                let page = &self.library.pages[target.unwrap()];
                let d = self.draft.as_mut().unwrap();
                d.edit.checkpoint(&d.buffer);
                let link = crate::markdown::inline_link(&page.title, &format!("{}.md", page.id));
                d.buffer.insert_str(&link);
            }
            Prompt::Discard => self.draft = None,
            Prompt::Restore => {
                let j = target.unwrap();
                self.library.restore(j)?;
                self.collapsed.remove(&j);
                self.reveal(j);
            }
            Prompt::Archive => {
                let at = self.position();
                self.library.trash(i, crate::persist::now_unix_secs())?;
                self.rebuild();
                self.select(self.tree.get(at).or(self.tree.last()).map_or(0, |r| r.0));
            }
            kind => {
                let mut page = self.library.pages[i].clone();
                match kind {
                    Prompt::Rename => page.title = title.to_string(),
                    Prompt::Move => page.parent = target.map(|j| self.library.pages[j].id.clone()),
                    Prompt::Icon => page.icon = choice.unwrap().1.chars().next().unwrap(),
                    _ => unreachable!(),
                }
                self.library.update(i, page)?;
                self.reveal(i);
            }
        }
        self.picker = None;
        Ok(())
    }
    pub(super) fn paste(&mut self, text: &str) -> bool {
        if let Some(p) = &mut self.picker {
            if !p.kind.confirm() {
                p.input.extend(text.chars().filter(|c| !c.is_control()));
                self.filter();
            }
        } else if let Some(d) = &mut self.draft {
            d.completion = None;
            d.edit.checkpoint(&d.buffer);
            let clean: String = text
                .replace("\r\n", "\n")
                .replace('\r', "\n")
                .chars()
                .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
                .collect();
            d.buffer.insert_str(&clean);
        } else {
            return false;
        }
        true
    }
    fn save(&mut self) -> io::Result<()> {
        if let Some(d) = &self.draft {
            let changed = self.library.bodies[self.selected] != d.buffer.text();
            self.library.write(self.selected, d.buffer.text())?;
            if changed {
                self.reader.reset();
            }
            self.reader.target = Some(d.buffer.cursor());
            self.draft = None;
        }
        Ok(())
    }

    pub(crate) fn indent(&self, depth: usize) -> usize {
        (depth * 2).min(usize::from(self.tree_area.width.saturating_sub(12)))
    }

    pub(super) fn mouse(&mut self, ev: MouseEvent, on_tab: bool) -> io::Result<bool> {
        if self.picker.is_some() {
            return Ok(true);
        }
        let pos = Position::new(ev.column, ev.row);
        let click = ev.kind == MouseEventKind::Down(MouseButton::Left);
        let step = match ev.kind {
            MouseEventKind::ScrollUp => -1,
            MouseEventKind::ScrollDown => 1,
            _ => 0,
        };
        // As on Tasks, don't move focus until the write succeeds.
        if click && (on_tab || self.tree_area.contains(pos)) {
            self.save()?;
        }
        if let Some(d) = &mut self.draft {
            if self.body_area.contains(pos) {
                d.completion = None;
                if click || ev.kind == MouseEventKind::Drag(MouseButton::Left) {
                    let r = self.body_area;
                    let y = d.top + usize::from(ev.row - r.y);
                    let col = usize::from(ev.column - r.x);
                    let at = match d.hit_rows.get(y) {
                        Some(EditRow::Rendered(byte)) => *byte,
                        Some(EditRow::Raw(row)) => {
                            d.buffer.offset_at(r.width as usize, true, *row, col)
                        }
                        None => d.buffer.offset_at(r.width as usize, true, y, col),
                    };
                    d.buffer.set_cursor(at);
                } else if step != 0 {
                    for _ in 0..3 {
                        if step < 0 {
                            d.buffer.up();
                        } else {
                            d.buffer.down();
                        }
                    }
                }
            }
            return Ok(true);
        }
        if self.tree_area.contains(pos) {
            if click {
                let row = (ev.row - self.tree_area.y) as usize + self.tree_top;
                if let Some(&(i, depth, branch)) = self.tree.get(row) {
                    self.select(i);
                    if branch && usize::from(ev.column - self.tree_area.x) <= self.indent(depth) + 1
                    {
                        if !self.collapsed.remove(&i) {
                            self.collapsed.insert(i);
                        }
                        self.rebuild();
                    }
                }
            } else if step != 0 {
                self.step(step);
            }
            return Ok(true);
        }
        if self.body_area.contains(pos) {
            if click && !self.tree.is_empty() {
                let row = self.scroll + usize::from(ev.row - self.body_area.y);
                let x = usize::from(ev.column - self.body_area.x);
                if let Some(&(_, _, at)) = self
                    .reader
                    .boxes
                    .iter()
                    .find(|&&(y, col, _)| y == row && (col..col + 3).contains(&x))
                {
                    self.follow(Action::Toggle(at))?;
                    // A mouse toggle is already visible; don't move it away from the pointer.
                    self.reader.target = None;
                } else {
                    if self.reader.offsets.len() > self.body_area.height as usize {
                        self.reader.target = self.reader.offsets.get(row).copied();
                    }
                    self.start();
                }
            } else {
                self.scroll = self.scroll.saturating_add_signed(step * 3);
            }
            return Ok(true);
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests;
