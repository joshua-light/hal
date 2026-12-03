//! Inbox-tab state: what each source said last, the items you hid, and the
//! cursor, which follows its item by key across polls.

use crate::inbox::{Group, Hidden, Item, Listing, Section};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct InboxView {
    /// What each source said last, by source name.
    pub sources: BTreeMap<String, Reading>,
    pub hidden: Hidden,
    /// The selected item's key, and where it stood: when its item leaves,
    /// the cursor stays at that place.
    selected: Option<(String, usize)>,
    /// Lines the page is scrolled toward its start from where it opens: a
    /// thread at its newest word, anything else at its top. Negative moves
    /// toward the end.
    pub page_scroll: i32,
    /// What sources said when asked to explain an item, by item key; kept
    /// while the item is listed.
    explanations: BTreeMap<String, Explanation>,
    /// The items whose page shows their explanation instead.
    explained: BTreeSet<String>,
}

/// An item told in plain words by its source.
#[derive(Clone, Debug, PartialEq)]
pub enum Explanation {
    /// The source is at it.
    Asked,
    Said(String),
    Failed(String),
}

/// A source's last answer. A failed poll keeps the listing before it, so a
/// network blip does not empty the tab.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    pub listing: Option<Listing>,
    pub error: Option<String>,
}

/// One line of the list: a section's heading and the gap before it, a
/// project's heading, a group's heading, or an item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Row<'a> {
    Gap,
    /// A section's heading, and how many items are on show in it.
    Section(&'a Section, usize),
    Project(&'a str),
    Group(&'a Group),
    Item(Picked<'a>),
}

/// An item, with the source and the group it came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picked<'a> {
    pub source: &'a str,
    pub group: &'a Group,
    pub item: &'a Item,
}

impl InboxView {
    /// Adopt a source's answer. Hidden keys are pruned only when every
    /// configured source has answered cleanly: a source that failed lists
    /// nothing, and would unhide all of its items.
    pub fn update(&mut self, source: &str, answer: Result<Listing, String>, configured: &[&str]) {
        let reading = self.sources.entry(source.to_string()).or_default();
        match answer {
            Ok(listing) => {
                reading.listing = Some(listing);
                reading.error = None;
            }
            Err(e) => reading.error = Some(e),
        }
        let clean = configured.iter().all(|name| {
            self.sources
                .get(*name)
                .is_some_and(|r| r.listing.is_some() && r.error.is_none())
        });
        if clean {
            let listed: Vec<String> = self.listed().map(|p| p.item.key.clone()).collect();
            self.hidden.keep_only(listed.iter().map(String::as_str));
        }
        let listed: BTreeSet<String> = self.listed().map(|p| p.item.key.clone()).collect();
        self.explanations.retain(|key, _| listed.contains(key));
        self.explained.retain(|key| listed.contains(key));
        self.settle();
    }

    /// Show the selected item's explanation in place of its page, or its
    /// page again. True when the source must be asked: it has not explained
    /// the item yet, or failed to.
    pub fn toggle_explanation(&mut self) -> bool {
        let Some(key) = self.selected().map(|p| p.item.key.clone()) else {
            return false;
        };
        self.page_scroll = 0;
        if self.explained.remove(&key) {
            return false;
        }
        self.explained.insert(key.clone());
        let ask = !matches!(
            self.explanations.get(&key),
            Some(Explanation::Asked | Explanation::Said(_))
        );
        if ask {
            self.explanations.insert(key, Explanation::Asked);
        }
        ask
    }

    /// Adopt what a source said when asked to explain `key`.
    pub fn adopt_explanation(&mut self, key: String, answer: Result<String, String>) {
        let explanation = match answer {
            Ok(text) => Explanation::Said(text),
            Err(e) => Explanation::Failed(e),
        };
        self.explanations.insert(key, explanation);
    }

    /// The explanation the page shows for `key` instead of the item, when
    /// it shows one.
    pub fn explanation(&self, key: &str) -> Option<&Explanation> {
        match self.explained.contains(key) {
            true => self.explanations.get(key),
            false => None,
        }
    }

    /// Every item every source lists, hidden or not, in source order.
    fn listed(&self) -> impl Iterator<Item = Picked<'_>> {
        self.sources.iter().flat_map(|(source, reading)| {
            reading.listing.iter().flat_map(move |listing| {
                listing.groups.iter().flat_map(move |group| {
                    group.items.iter().map(move |item| Picked {
                        source,
                        group,
                        item,
                    })
                })
            })
        })
    }

    /// The items on show: every listed one you did not hide.
    pub fn items(&self) -> Vec<Picked<'_>> {
        self.listed()
            .filter(|p| !self.hidden.contains(&p.item.key))
            .collect()
    }

    /// The list as drawn: each section with something on show under its
    /// heading, a gap before every one but the first; in it, each project
    /// under its name, a gap before every one but the first, and each group with something on show under its
    /// title, when it has one.
    pub fn rows(&self) -> Vec<Row<'_>> {
        let items = self.items();
        let mut rows = Vec::new();
        let mut section: Option<&Section> = None;
        let mut group: Option<&Group> = None;
        for (i, picked) in items.iter().enumerate() {
            let here = picked.group.section.as_ref();
            if let Some(entered) = here.filter(|_| here != section) {
                if !rows.is_empty() {
                    rows.push(Row::Gap);
                }
                let count = items[i..]
                    .iter()
                    .take_while(|p| p.group.section.as_ref() == here)
                    .count();
                rows.push(Row::Section(entered, count));
            }
            let moved = here != section;
            section = here;
            if !group.is_some_and(|g| std::ptr::eq(g, picked.group)) {
                let project = picked.group.project.as_deref();
                let before = group.and_then(|g| g.project.as_deref());
                if let Some(name) = project.filter(|_| moved || project != before) {
                    // Projects in one section stand apart, as sections do.
                    if !moved {
                        rows.push(Row::Gap);
                    }
                    rows.push(Row::Project(name));
                }
                if !picked.group.title.is_empty() {
                    rows.push(Row::Group(picked.group));
                }
                group = Some(picked.group);
            }
            rows.push(Row::Item(*picked));
        }
        rows
    }

    pub fn selected(&self) -> Option<Picked<'_>> {
        let items = self.items();
        let i = self.selected_index(&items)?;
        items.get(i).copied()
    }

    fn selected_index(&self, items: &[Picked<'_>]) -> Option<usize> {
        let (key, at) = self.selected.as_ref()?;
        items
            .iter()
            .position(|p| &p.item.key == key)
            .or_else(|| (!items.is_empty()).then(|| (*at).min(items.len() - 1)))
    }

    /// Put the cursor back on a real item after the list changed.
    fn settle(&mut self) {
        let items = self.items();
        let i = self.selected_index(&items).unwrap_or(0);
        let next = items.get(i).map(|p| (p.item.key.clone(), i));
        if next.as_ref().map(|n| &n.0) != self.selected.as_ref().map(|s| &s.0) {
            self.page_scroll = 0;
        }
        self.selected = next;
    }

    pub fn nav(&mut self, delta: isize) {
        let items = self.items();
        let Some(i) = self.selected_index(&items) else {
            return;
        };
        let max = items.len() as isize - 1;
        self.select((i as isize + delta).clamp(0, max) as usize);
    }

    /// Put the cursor on item `i` of [`Self::items`].
    pub fn select(&mut self, i: usize) {
        let key = self.items().get(i).map(|p| p.item.key.clone());
        if let Some(key) = key {
            if self.selected.as_ref().map(|s| &s.0) != Some(&key) {
                self.page_scroll = 0;
            }
            self.selected = Some((key, i));
        }
    }

    /// Mark the selected item seen: hidden until it moves on. The cursor
    /// stays put.
    pub fn hide_selected(&mut self) -> bool {
        let Some(key) = self.selected().map(|p| p.item.key.clone()) else {
            return false;
        };
        self.hidden.hide(&key);
        self.settle();
        true
    }

    /// Hide every item of the selected item's group; its title, when there
    /// was one. The cursor moves to the next group.
    pub fn hide_selected_group(&mut self) -> Option<String> {
        let picked = self.selected()?;
        let title = picked.group.title.clone();
        let keys: Vec<String> = picked.group.items.iter().map(|i| i.key.clone()).collect();
        self.hidden.hide_all(keys.iter().map(String::as_str));
        self.settle();
        Some(title)
    }

    /// Whether some source has answered, so an empty list means nothing waits.
    pub fn loaded(&self) -> bool {
        self.sources.values().any(|r| r.listing.is_some())
    }

    /// Why sources failed, one line each.
    pub fn errors(&self) -> impl Iterator<Item = &str> {
        self.sources.values().filter_map(|r| r.error.as_deref())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn listing(groups: &[(&str, &[&str])]) -> Listing {
        Listing {
            groups: groups
                .iter()
                .map(|(title, keys)| Group {
                    title: title.to_string(),
                    items: keys
                        .iter()
                        .map(|k| Item {
                            key: k.to_string(),
                            title: k.to_string(),
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                })
                .collect(),
        }
    }

    fn keys(view: &InboxView) -> Vec<String> {
        view.items().iter().map(|p| p.item.key.clone()).collect()
    }

    #[test]
    fn rows_put_each_group_over_its_items() {
        let mut view = InboxView::default();
        view.update(
            "bb",
            Ok(listing(&[("pr1", &["a", "b"]), ("pr2", &["c"])])),
            &["bb"],
        );
        let rows: Vec<String> = view
            .rows()
            .iter()
            .map(|r| match r {
                Row::Gap => String::new(),
                Row::Section(s, n) => format!("## {} {n}", s.name),
                Row::Project(name) => format!("+ {name}"),
                Row::Group(g) => format!("# {}", g.title),
                Row::Item(p) => p.item.key.clone(),
            })
            .collect();
        assert_eq!(rows, ["# pr1", "a", "b", "# pr2", "c"]);
    }

    // Sections head their groups with a gap between them; a group with no
    // title puts its items straight under its section.
    #[test]
    fn sections_head_their_groups_with_a_gap_between() {
        let mut view = InboxView::default();
        let mut listing = listing(&[("", &["r1", "r2"]), ("pr1", &["a"]), ("pr2", &["b"])]);
        let prs = Section {
            name: "PRs".into(),
            icon: None,
        };
        let comments = Section {
            name: "Comments".into(),
            icon: None,
        };
        listing.groups[0].section = Some(prs);
        listing.groups[1].section = Some(comments.clone());
        listing.groups[2].section = Some(comments);
        view.update("bb", Ok(listing), &["bb"]);
        let rows: Vec<String> = view
            .rows()
            .iter()
            .map(|r| match r {
                Row::Gap => String::new(),
                Row::Section(s, n) => format!("## {} {n}", s.name),
                Row::Project(name) => format!("+ {name}"),
                Row::Group(g) => format!("# {}", g.title),
                Row::Item(p) => p.item.key.clone(),
            })
            .collect();
        assert_eq!(
            rows,
            [
                "## PRs 2",
                "r1",
                "r2",
                "",
                "## Comments 2",
                "# pr1",
                "a",
                "# pr2",
                "b"
            ]
        );
    }

    // Groups in a row with the same project share one heading, with a gap
    // between projects; a section starts its projects over.
    #[test]
    fn a_project_heads_its_groups_once() {
        let mut view = InboxView::default();
        let mut listing = listing(&[
            ("", &["r1"]),
            ("", &["r2"]),
            ("pr1", &["a"]),
            ("pr2", &["b"]),
        ]);
        let section = |name: &str| Section {
            name: name.into(),
            icon: None,
        };
        for (group, (s, project)) in listing.groups.iter_mut().zip([
            ("PRs", "core"),
            ("PRs", "web"),
            ("Comments", "web"),
            ("Comments", "web"),
        ]) {
            group.section = Some(section(s));
            group.project = Some(project.into());
        }
        view.update("bb", Ok(listing), &["bb"]);
        let rows: Vec<String> = view
            .rows()
            .iter()
            .map(|r| match r {
                Row::Gap => String::new(),
                Row::Section(s, n) => format!("## {} {n}", s.name),
                Row::Project(name) => format!("+ {name}"),
                Row::Group(g) => format!("# {}", g.title),
                Row::Item(p) => p.item.key.clone(),
            })
            .collect();
        assert_eq!(
            rows,
            [
                "## PRs 2",
                "+ core",
                "r1",
                "",
                "+ web",
                "r2",
                "",
                "## Comments 2",
                "+ web",
                "# pr1",
                "a",
                "# pr2",
                "b"
            ]
        );
    }

    // The cursor follows its item when items above it leave, and stays at
    // its place when its own item leaves.
    #[test]
    fn the_cursor_follows_its_item_across_polls() {
        let mut view = InboxView::default();
        view.update("bb", Ok(listing(&[("pr", &["a", "b", "c"])])), &["bb"]);
        view.nav(1);
        view.update("bb", Ok(listing(&[("pr", &["b", "c"])])), &["bb"]);
        assert_eq!(view.selected().unwrap().item.key, "b");
        view.update("bb", Ok(listing(&[("pr", &["c", "d"])])), &["bb"]);
        assert_eq!(view.selected().unwrap().item.key, "c");
    }

    #[test]
    fn a_hidden_item_leaves_the_list_until_its_key_changes() {
        crate::test_util::with_temp_home(|| {
            let mut view = InboxView::default();
            view.update("bb", Ok(listing(&[("pr", &["t@1", "u@1"])])), &["bb"]);
            assert!(view.hide_selected());
            assert_eq!(keys(&view), ["u@1"]);
            assert_eq!(view.selected().unwrap().item.key, "u@1");
            view.update("bb", Ok(listing(&[("pr", &["t@2", "u@1"])])), &["bb"]);
            assert_eq!(keys(&view), ["t@2", "u@1"]);
        });
    }

    #[test]
    fn hiding_a_group_hides_each_of_its_items_and_moves_to_the_next() {
        crate::test_util::with_temp_home(|| {
            let mut view = InboxView::default();
            view.update(
                "bb",
                Ok(listing(&[("pr1", &["a", "b"]), ("pr2", &["c"])])),
                &["bb"],
            );
            view.nav(1);
            assert_eq!(view.hide_selected_group().as_deref(), Some("pr1"));
            assert_eq!(keys(&view), ["c"]);
            assert_eq!(view.selected().unwrap().item.key, "c");
            view.update(
                "bb",
                Ok(listing(&[("pr1", &["a", "b@2"]), ("pr2", &["c"])])),
                &["bb"],
            );
            assert_eq!(keys(&view), ["b@2", "c"]);
        });
    }

    // A failed poll keeps what the source said before, and keeps the keys
    // it hid: with nothing listed, pruning would unhide them all.
    #[test]
    fn a_failed_poll_keeps_the_listing_and_the_hidden_keys() {
        crate::test_util::with_temp_home(|| {
            let mut view = InboxView::default();
            let both = ["bb", "gh"];
            view.update("bb", Ok(listing(&[("pr", &["a", "b"])])), &both);
            view.update("gh", Ok(listing(&[("pr", &["g"])])), &both);
            view.hide_selected();
            view.update("bb", Err("bb: offline".into()), &both);
            view.update("gh", Ok(listing(&[("pr", &["g"])])), &both);
            assert_eq!(keys(&view), ["b", "g"]);
            assert!(view.hidden.contains("a"));
            assert_eq!(view.errors().collect::<Vec<_>>(), ["bb: offline"]);
        });
    }
}
