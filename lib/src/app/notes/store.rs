//! A user-owned outline independent of the Markdown. Moving or renaming a
//! page never changes its path, so links (and other outlines) stay valid.
use crate::markdown::Index;
use crate::persist;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};
use uuid::Uuid;

/// What a page wears until it is given an icon of its own.
pub(crate) const PAGE_ICON: char = '󱇗';
pub(crate) const TRASH_DAYS: i64 = 30;
const DAY: i64 = 86400;

/// One deletion is a single restore unit. An earlier, independent deletion
/// under the same parent must not inherit its parent's new deadline.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Trash {
    root: String,
    deleted_at: i64,
}
impl Trash {
    fn expires(&self) -> i64 {
        self.deleted_at.saturating_add(TRASH_DAYS * DAY)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Page {
    pub id: String,
    pub parent: Option<String>,
    pub title: String,
    pub icon: char,
    #[serde(default)]
    pub archived: bool,
    // Undated archives from older versions are never automatically purged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) trash: Option<Trash>,
}
impl Page {
    pub fn new(title: String, parent: Option<String>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            title,
            parent,
            icon: PAGE_ICON,
            archived: false,
            trash: None,
        }
    }
}

#[derive(Default)]
pub struct Library {
    pub dirty: bool,
    root: PathBuf,
    pub pages: Vec<Page>,
    pub bodies: Vec<String>,
    pub indexes: Vec<Index>,
}

pub(super) fn outline(root: &Path) -> io::Result<Vec<Page>> {
    let data = match fs::read(root.join("tree.json")) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
    };
    Ok(serde_json::from_slice(&data)?)
}

pub(super) fn validate(pages: &[Page]) -> io::Result<()> {
    let mut ids = HashSet::new();
    for p in pages {
        if Uuid::parse_str(&p.id).is_err() || !ids.insert(&p.id) || p.title.trim().is_empty() {
            return Err(io::Error::other("invalid or duplicate note in tree.json"));
        }
    }
    // Refuse a malformed deletion group before acting on any expiry date.
    let by_id: HashMap<_, _> = pages.iter().map(|p| (p.id.as_str(), p)).collect();
    for p in pages {
        if let Some(t) = &p.trash {
            let parent = p.parent.as_deref().and_then(|id| by_id.get(id));
            if !p.archived
                || t.deleted_at <= 0
                || (p.id != t.root && parent.is_none_or(|q| q.trash != p.trash))
            {
                return Err(io::Error::other("invalid trash group in tree.json"));
            }
        }
    }
    // Only pages reachable from a root belong in the outline.
    let mut pending: HashSet<_> = pages.iter().map(|p| p.id.as_str()).collect();
    while !pending.is_empty() {
        let before = pending.len();
        for page in pages {
            if page
                .parent
                .as_ref()
                .is_none_or(|id| ids.contains(id) && !pending.contains(id.as_str()))
            {
                pending.remove(page.id.as_str());
            }
        }
        if pending.len() == before {
            return Err(io::Error::other("missing parent or cycle in tree.json"));
        }
    }
    Ok(())
}

impl Library {
    pub fn load(root: PathBuf) -> io::Result<Self> {
        Self::load_at(root, persist::now_unix_secs())
    }
    pub(super) fn load_at(root: PathBuf, now: i64) -> io::Result<Self> {
        let mut pages = outline(&root)?;
        validate(&pages)?;
        let expired = |p: &Page| p.trash.as_ref().is_some_and(|t| t.expires() <= now);
        let dirty = pages.iter().any(expired);
        if dirty {
            // A second instance may have restored the branch since our read.
            let _lock = persist::lock_exclusive(&root.join("tree.lock"))?;
            pages = outline(&root)?;
            validate(&pages)?;
            let removed: HashSet<_> = pages
                .iter()
                .filter(|p| expired(p))
                .map(|p| p.id.clone())
                .collect();
            pages.retain(|p| !expired(p));
            for p in &mut pages {
                if p.parent.as_ref().is_some_and(|id| removed.contains(id)) {
                    p.parent = None;
                }
            }
            validate(&pages)?;
            // Commit the outline first: no live entry may reference a file
            // already unlinked if the metadata write fails or hal exits.
            persist::save_json(&root.join("tree.json"), &pages)?;
            for id in removed {
                if let Err(e) = fs::remove_file(root.join(format!("{id}.md"))) {
                    if e.kind() != io::ErrorKind::NotFound {
                        log::warn!("cannot remove expired note {id}: {e}");
                    }
                }
            }
        }
        let bodies = pages
            .iter()
            .map(|p| fs::read_to_string(root.join(format!("{}.md", p.id))))
            .collect::<io::Result<Vec<_>>>()?;
        Ok(Self {
            dirty,
            root,
            pages,
            indexes: bodies.iter().map(|s| Index::parse(s)).collect(),
            bodies,
        })
    }
    pub fn index(&self, id: &str) -> Option<usize> {
        self.pages.iter().position(|p| p.id == id)
    }
    pub fn parent(&self, i: usize) -> Option<usize> {
        self.index(self.pages[i].parent.as_deref()?)
    }
    pub fn ancestors(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.parent(i), |&at| self.parent(at))
    }
    pub fn path(&self, i: usize) -> String {
        let mut names = vec![self.pages[i].title.as_str()];
        names.extend(self.ancestors(i).map(|at| self.pages[at].title.as_str()));
        names.reverse();
        names.join("  /  ")
    }
    fn lock(&self) -> io::Result<fs::File> {
        if self.root.as_os_str().is_empty() {
            return Err(io::Error::other("library not loaded; reload first"));
        }
        let mut dir = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.recursive(true).create(&self.root)?;
        let lock = persist::lock_exclusive(&self.root.join("tree.lock"))?;
        if outline(&self.root)? != self.pages {
            return Err(io::Error::other("outline changed elsewhere; reload first"));
        }
        Ok(lock)
    }
    /// Walk the stored outline, including children hidden by a folded row.
    pub fn branch(&self, i: usize) -> Vec<usize> {
        let mut children: HashMap<&str, Vec<usize>> = HashMap::new();
        for (j, p) in self.pages.iter().enumerate().filter(|(_, p)| !p.archived) {
            if let Some(id) = p.parent.as_deref() {
                children.entry(id).or_default().push(j);
            }
        }
        let mut branch = vec![i];
        let mut at = 0;
        while at < branch.len() {
            if let Some(kids) = children.remove(self.pages[branch[at]].id.as_str()) {
                branch.extend(kids);
            }
            at += 1;
        }
        branch
    }
    fn commit_outline(&mut self, pages: Vec<Page>) -> io::Result<()> {
        let _lock = self.lock()?;
        validate(&pages)?;
        persist::save_json(&self.root.join("tree.json"), &pages)?;
        self.dirty = true;
        self.pages = pages;
        Ok(())
    }
    pub fn trash(&mut self, i: usize, now: i64) -> io::Result<()> {
        let group = Trash {
            root: self.pages[i].id.clone(),
            deleted_at: now,
        };
        let mut next = self.pages.clone();
        for j in self.branch(i) {
            next[j].archived = true;
            next[j].trash = Some(group.clone());
        }
        self.commit_outline(next)
    }
    pub fn restore(&mut self, i: usize) -> io::Result<()> {
        let mut next = self.pages.clone();
        let group = &self.pages[i].trash;
        for (j, p) in next.iter_mut().enumerate() {
            if j == i || (group.is_some() && p.trash == *group) {
                p.archived = false;
                p.trash = None;
            }
        }
        if self.parent(i).is_some_and(|parent| next[parent].archived) {
            next[i].parent = None;
        }
        self.commit_outline(next)
    }
    pub fn trash_rows(&self, query: &str, now: i64) -> Vec<(Option<usize>, String)> {
        let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, page) in self.pages.iter().enumerate().filter(|(_, p)| p.archived) {
            let root = page
                .trash
                .as_ref()
                .map_or(page.id.as_str(), |t| t.root.as_str());
            groups.entry(root).or_default().push(i);
        }
        let mut rows = Vec::new();
        for (i, page) in self.pages.iter().enumerate() {
            let Some(group) = groups.get(page.id.as_str()) else {
                continue;
            };
            let path = self.path(i);
            if !path.to_lowercase().contains(query)
                && !group
                    .iter()
                    .any(|&j| self.pages[j].title.to_lowercase().contains(query))
            {
                continue;
            }
            let time = page.trash.as_ref().map_or_else(
                || "archive".into(),
                |t| {
                    let days = t
                        .expires()
                        .saturating_sub(now)
                        .max(0)
                        .saturating_add(DAY - 1)
                        / DAY;
                    format!("{days}d left")
                },
            );
            let count = if group.len() > 1 {
                format!(" +{}", group.len() - 1)
            } else {
                String::new()
            };
            rows.push((Some(i), format!("{time}  {}{count}  {path}", page.icon)));
        }
        rows.sort_by_key(|&(i, _)| {
            std::cmp::Reverse(self.pages[i.unwrap()].trash.as_ref().map(|t| t.deleted_at))
        });
        rows
    }
    /// Sibling order is outline order. Children reference parents by id,
    /// not position: swapping two rows moves their entire subtrees.
    pub fn reorder(&mut self, i: usize, earlier: bool) -> io::Result<Option<usize>> {
        let sibling =
            |&j: &usize| !self.pages[j].archived && self.pages[j].parent == self.pages[i].parent;
        let other = if earlier {
            (0..i).rev().find(sibling)
        } else {
            (i + 1..self.pages.len()).find(sibling)
        };
        if let Some(j) = other {
            let _lock = self.lock()?;
            let mut next = self.pages.clone();
            next.swap(i, j);
            persist::save_json(&self.root.join("tree.json"), &next)?;
            self.dirty = true;
            self.pages = next;
            self.bodies.swap(i, j);
            self.indexes.swap(i, j);
        }
        Ok(other)
    }
    pub fn update(&mut self, index: usize, page: Page) -> io::Result<()> {
        let _lock = self.lock()?;
        let mut next = self.pages.clone();
        let new = index == next.len();
        if new {
            next.push(page);
        } else {
            next[index] = page;
        }
        validate(&next)?;
        if new {
            let path = self.root.join(format!("{}.md", next[index].id));
            fs::File::create_new(path)?;
        }
        persist::save_json(&self.root.join("tree.json"), &next)?;
        if new {
            self.bodies.push(String::new());
            self.indexes.push(Index::default());
        }
        self.dirty = true;
        self.pages = next;
        Ok(())
    }
    pub fn write(&mut self, i: usize, text: &str) -> io::Result<()> {
        if self.bodies[i] == text {
            return Ok(());
        }
        let id = &self.pages[i].id;
        let _lock = persist::lock_exclusive(&self.root.join("tree.lock"))?;
        // Another instance may have trashed or purged this page while the
        // editor was open. Unrelated changes to the outline don't block a save.
        let active = outline(&self.root)?
            .iter()
            .any(|p| p.id == *id && !p.archived);
        let path = self.root.join(format!("{id}.md"));
        if !active || fs::read_to_string(&path)? != self.bodies[i] {
            let recovery = self.root.join(format!("{id}.{}.draft.md", Uuid::new_v4()));
            persist::write_atomic(&recovery, text.as_bytes())?;
            return Err(io::Error::other(format!(
                "changed elsewhere; draft saved at {}",
                recovery.display()
            )));
        }
        persist::write_atomic(&path, text.as_bytes())?;
        self.dirty = true;
        self.bodies[i] = text.into();
        self.indexes[i] = Index::parse(text);
        Ok(())
    }
}
