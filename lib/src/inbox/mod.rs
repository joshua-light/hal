//! The Inbox: what waits on you, read from the sources you configure.
//!
//! A source is a program under `[inbox.sources.<name>]`: your own `command`,
//! or a [`Plugin`] hal ships, which is the same thing written for you. hal
//! knows nothing of what it reads (a code host, a tracker); it hands the
//! source its settings and runs `<command> list`, and reads one JSON
//! document from its stdout:
//!
//! ```json
//! { "groups": [ { "title": "repo#12 Fix the thing", "url": "https://…",
//!                 "note": "2 with the fixer",
//!                 "items": [ { "key": "…", "kind": "question",
//!                              "title": "Should this be 3.0.0?",
//!                              "where": "waitTasks.js:69", "who": "Claude",
//!                              "url": "https://…", "body": "Markdown",
//!                              "comments": [ { "who": "You", "mine": true,
//!                                              "text": "Markdown",
//!                                              "at": 1796219557 } ],
//!                              "picks": 3, "resolvable": true,
//!                              "explainable": true,
//!                              "done": false, "color": "yellow" } ] } ] }
//! ```
//!
//! A group may name its `section` (`{"name": "PRs", "icon": ""}`): the
//! list draws each section as a heading with a gap before it, and a group
//! with an empty title puts its items straight under that heading. A group
//! may also name its `project`: groups in a row with the same project share
//! one heading inside their section.
//!
//! Only `key` and `title` are required. An item with `comments` is drawn as
//! a thread, oldest first; `body` is for an item that is not one. An item's key names its current
//! state, not just the thing: when the thing moves on (a new comment), the
//! source gives it a new key, so an item you hid comes back. An item with
//! `picks` offers numbered options, and a number key runs
//! `<command> act <key> pick <n>`. An item that is `resolvable` can be
//! closed where it lives: `<command> act <key> resolve`. The first line an
//! act prints is the status. An item that is `explainable` can be told in
//! plain words: `<command> explain <key>` prints Markdown, shown in place of
//! the item's page. An item's `color` paints its dot in place of the
//! colour hal would choose.

mod hidden;
mod plugin;
mod settings;
mod source;

pub use hidden::Hidden;
pub use plugin::Plugin;
pub use source::{Source, SETTINGS_ENV, STATE_ENV};

use serde::Deserialize;

/// What one source says waits on you.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Listing {
    #[serde(default)]
    pub groups: Vec<Group>,
}

/// Items that belong together: one pull request's threads.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Group {
    /// The heading over the items; empty for none.
    #[serde(default)]
    pub title: String,
    /// The part of the list the group belongs to.
    #[serde(default)]
    pub section: Option<Section>,
    /// The project the group sits in, inside its section: groups in a row
    /// with the same project share one heading over them.
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    /// A word about the group that is not an item: what someone else has
    /// in hand.
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub items: Vec<Item>,
}

/// A part of the list: pull requests to review, comments to answer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Section {
    pub name: String,
    /// A Nerd Font glyph ahead of the name.
    #[serde(default)]
    pub icon: Option<String>,
}

/// One thing that waits on you.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Item {
    pub key: String,
    pub title: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default, rename = "where")]
    pub place: Option<String>,
    #[serde(default)]
    pub who: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub body: String,
    /// The item as a conversation, oldest first. Empty for an item that is
    /// not one; its `body` is shown instead.
    #[serde(default)]
    pub comments: Vec<Comment>,
    /// How many numbered options the item offers; 0 for none.
    #[serde(default)]
    pub picks: u8,
    /// Whether the source can close the item where it lives.
    #[serde(default)]
    pub resolvable: bool,
    /// Whether the source can tell what the item is about in plain words.
    #[serde(default)]
    pub explainable: bool,
    /// Whether you already did your part (approved a review): it stays
    /// listed, quieter.
    #[serde(default)]
    pub done: bool,
    /// The dot's colour, when the source says it: a name, `0`–`255` or
    /// `#rrggbb`, as `[theme.colors]` spells one.
    #[serde(default)]
    pub color: Option<crate::config::theme::ThemeColor>,
}

/// One word in an item's conversation.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Comment {
    pub who: String,
    /// Whether you wrote it.
    #[serde(default)]
    pub mine: bool,
    /// Whether an agent wrote it, not a person.
    #[serde(default)]
    pub agent: bool,
    /// A short label the source puts on it: a review's severity.
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub text: String,
    /// When it was written, unix seconds.
    #[serde(default)]
    pub at: Option<i64>,
}

/// What you can do to an item through its source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Answer its numbered question with option `n`.
    Pick(u8),
    /// Close it where it lives: it is done.
    Resolve,
}

impl Act {
    /// The words after `act <key>` on the source's command line.
    pub fn words(self) -> Vec<String> {
        match self {
            Act::Pick(n) => vec!["pick".into(), n.to_string()],
            Act::Resolve => vec!["resolve".into()],
        }
    }
}

impl Item {
    /// Whether `n` is one of the item's options.
    pub fn offers(&self, n: u8) -> bool {
        (1..=self.picks.min(9)).contains(&n)
    }
}

impl Listing {
    pub fn parse(json: &str) -> Result<Listing, String> {
        serde_json::from_str(json).map_err(|e| format!("not an Inbox listing: {e}"))
    }

    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.groups.iter().flat_map(|g| g.items.iter())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_needs_only_keys_and_titles() {
        let listing =
            Listing::parse(r#"{"groups":[{"title":"g","items":[{"key":"k","title":"t"}]}]}"#)
                .unwrap();
        let item = listing.items().next().unwrap();
        assert_eq!(
            (item.key.as_str(), item.picks, item.place.as_deref()),
            ("k", 0, None)
        );
    }

    #[test]
    fn where_names_the_place() {
        let listing = Listing::parse(
            r#"{"groups":[{"title":"g","items":[{"key":"k","title":"t","where":"a.rs:3","picks":3}]}]}"#,
        )
        .unwrap();
        let item = listing.items().next().unwrap();
        assert_eq!(item.place.as_deref(), Some("a.rs:3"));
        assert!(item.offers(3) && !item.offers(4) && !item.offers(0));
    }

    #[test]
    fn anything_else_is_an_error_not_an_empty_inbox() {
        assert!(Listing::parse("Traceback (most recent call last)").is_err());
    }
}
