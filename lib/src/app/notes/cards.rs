//! Board cards as notes see them. Notes sync between machines, the board does
//! not: a link carries the card's name for where the card is missing, and
//! shows the current one where it isn't.
use super::Draft;
use crate::app::picker_list::{rank_rows, step, Searchable};
use crate::app::TextBuffer;
use crate::keymap::EditorKey as E;
use crate::tasks::store::{TaskState, TaskStatus};
use std::{cmp::Reverse, ops::Range};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Card {
    pub id: String,
    pub name: String,
    pub status: TaskStatus,
}

/// Open cards first, the latest touched leading.
#[derive(Default, PartialEq, Eq)]
pub(crate) struct Cards(Vec<Card>);

impl Cards {
    pub fn of(tasks: &[TaskState]) -> Self {
        let mut tasks: Vec<_> = tasks.iter().collect();
        tasks.sort_by_key(|t| (t.status == TaskStatus::Done, Reverse(t.updated_at)));
        Self(
            tasks
                .into_iter()
                .map(|t| Card {
                    id: t.task_id.clone(),
                    name: crate::models::first_line_truncated(&t.name(), 72),
                    status: t.status,
                })
                .collect(),
        )
    }
    pub fn get(&self, id: &str) -> Option<&Card> {
        self.0.iter().find(|c| c.id == id)
    }
    pub fn name(&self, id: &str) -> Option<&str> {
        self.get(id).map(|c| c.name.as_str())
    }
    fn matching(&self, query: &str) -> Vec<Card> {
        let cards = self.0.iter().map(|c| Searchable {
            label: &c.name,
            detail: c.status.board_label(),
            id: Some(&c.id),
        });
        rank_rows(query, cards)
            .into_iter()
            .map(|row| self.0[row.choice].clone())
            .collect()
    }
}

/// The cards offered for the `#word` being typed. The word stays ordinary
/// text until one is accepted, so tags and headings are typed as ever.
pub(crate) struct Completion {
    pub word: Range<usize>,
    pub cards: Vec<Card>,
    pub selected: usize,
}

impl Completion {
    fn of(buffer: &TextBuffer, cards: &Cards) -> Option<Self> {
        let word = crate::markdown::hashtag_before(buffer.text(), buffer.cursor())?;
        let cards = cards.matching(&buffer.text()[word.start + 1..word.end]);
        (!cards.is_empty()).then_some(Self {
            word,
            cards,
            selected: 0,
        })
    }
}

impl Draft {
    pub(super) fn suggest(&mut self, cards: &Cards) {
        self.completion = Completion::of(&self.buffer, cards);
    }
    /// Returns false for keys that belong to the editor. Those close the
    /// list; typing opens it again.
    pub(super) fn complete(&mut self, key: Option<E>) -> bool {
        let Some(mut c) = self.completion.take() else {
            return false;
        };
        match key {
            Some(E::Up) => c.selected = step(c.selected, -1, c.cards.len()),
            Some(E::Down) => c.selected = step(c.selected, 1, c.cards.len()),
            Some(E::NextField) => {
                self.edit.checkpoint(&self.buffer);
                let card = &c.cards[c.selected];
                let link = crate::markdown::inline_link(&card.name, &format!("#{}", card.id));
                self.buffer.replace_range(c.word, &link);
                return true;
            }
            Some(E::Close) => return true,
            _ => return false,
        }
        self.completion = Some(c);
        true
    }
}
