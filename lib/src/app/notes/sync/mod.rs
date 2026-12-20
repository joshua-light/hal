//! Optional notebook replication. Each remote has its own bare object cache
//! and last-applied commit. No network I/O while holding the notebook lock.
mod git;
mod merge;
mod scheduler;
use super::store::{self, Page};
use crate::{config::NotesConfig, persist};
use fs2::FileExt;
pub use scheduler::Scheduler;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::{collections::BTreeMap, fs, io, path::Path};

#[derive(Default, Clone, Debug, PartialEq, Eq)]
struct Snapshot {
    pages: Vec<Page>,
    bodies: BTreeMap<String, String>,
}
fn validate_snapshot(s: &Snapshot) -> io::Result<()> {
    store::validate(&s.pages)?;
    if s.bodies.len() != s.pages.len() || s.pages.iter().any(|p| !s.bodies.contains_key(&p.id)) {
        return Err(io::Error::other(
            "notebook tree and Markdown files do not match",
        ));
    }
    Ok(())
}
fn regular(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(m) if m.is_file() => Ok(true),
        Ok(_) => Err(io::Error::other(
            "refusing to sync symlinks or special files",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
fn read_local(root: &Path) -> io::Result<Snapshot> {
    regular(&root.join("tree.json"))?;
    let pages = store::outline(root)?;
    store::validate(&pages)?;
    let mut bodies = BTreeMap::new();
    for page in &pages {
        let path = root.join(format!("{}.md", page.id));
        regular(&path)?;
        bodies.insert(page.id.clone(), fs::read_to_string(path)?);
    }
    Ok(Snapshot { pages, bodies })
}
fn install(root: &Path, old: &Snapshot, new: &Snapshot) -> io::Result<()> {
    // Publish new pages (especially conflict copies) before changing active
    // content. Never stage or overwrite drafts, lock files or other extras.
    for (id, text) in &new.bodies {
        if old.bodies.contains_key(id) {
            continue;
        }
        let path = root.join(format!("{id}.md"));
        if regular(&path)? {
            if fs::read_to_string(&path)? != *text {
                return Err(io::Error::other("untracked Markdown file blocks sync"));
            }
        } else {
            persist::write_atomic(&path, text.as_bytes())?;
        }
    }
    if old.pages != new.pages {
        persist::save_json(&root.join("tree.json"), &new.pages)?;
    }
    for (id, text) in &old.bodies {
        let path = root.join(format!("{id}.md"));
        match new.bodies.get(id) {
            Some(next) if next != text => persist::write_atomic(&path, next.as_bytes())?,
            None => fs::remove_file(path)?,
            _ => {}
        }
    }
    Ok(())
}

#[derive(Default)]
struct Report {
    editing: Arc<AtomicBool>,
    deferred: bool,
    snapshot: Option<Snapshot>,
    pub pulled: bool,
    pub pushed: bool,
    pub conflicts: usize,
    pub error: Option<String>,
}

fn run(config: &NotesConfig, editing: Arc<AtomicBool>) -> Report {
    let mut report = Report {
        editing,
        ..Default::default()
    };
    if !config.repo.trim().is_empty() {
        let result = crate::platform::paths::hal_home()
            .ok_or_else(|| io::Error::other("missing home directory"))
            .and_then(|home| cycle(&home, config, &mut report));
        if let Err(e) = result {
            report.error = Some(e.to_string());
        }
    }
    report
}
fn cycle(home: &Path, config: &NotesConfig, report: &mut Report) -> io::Result<()> {
    let root = home.join("notes");
    let cache = home.join("notes-sync");
    let mut dir = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dir.mode(0o700);
    }
    dir.recursive(true).create(&cache)?;
    dir.create(&root)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(cache.join("sync.lock"))?;
    if let Err(e) = lock.try_lock_exclusive() {
        if e.kind() == io::ErrorKind::WouldBlock {
            report.deferred = true;
            return Ok(());
        }
        return Err(e);
    }
    let git = git::Git::open(&cache, config)?;
    let base_id = git.base()?;
    let head = git.fetch(base_id.as_deref())?;
    let previous = if base_id != head {
        Some(git.read(base_id.as_deref(), false)?)
    } else {
        None
    };
    let remote = git.read(
        head.as_deref(),
        previous.as_ref().is_some_and(|s| !s.pages.is_empty()),
    )?;
    let base = previous.as_ref().unwrap_or(&remote);
    let tree_lock = root.join("tree.lock");
    let local = {
        let _guard = persist::lock_exclusive(&tree_lock)?;
        read_local(&root)?
    };
    if !base.pages.is_empty() && !regular(&root.join("tree.json"))? {
        return Err(io::Error::other(
            "local tree.json missing; refusing to publish deletions",
        ));
    }
    let (next, conflicts) = merge::reconcile(base, &local, &remote)?;
    if next != local {
        let _guard = persist::lock_exclusive(&tree_lock)?;
        if read_local(&root)? != local {
            return Err(io::Error::other(
                "local changes during sync; retrying later",
            ));
        }
        if report.editing.load(Ordering::Acquire) {
            report.deferred = true;
            return Ok(());
        }
        install(&root, &local, &next)?;
        report.pulled = true;
        report.conflicts = conflicts;
    }
    // Advance to the fetched base *before* pushing. If another client wins
    // the race or we're offline, the next cycle merges only its new edits.
    if let Some(tip) = head.as_deref().filter(|_| head != base_id) {
        git.remember(tip)?;
    }
    if next != remote {
        let commit = git.commit(head.as_deref(), &remote, &next)?;
        git.push(&commit)?;
        git.remember(&commit)?;
        report.pushed = true;
    }
    report.snapshot = Some(next);
    Ok(())
}

#[cfg(test)]
mod tests;
