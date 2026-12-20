//! Three-way reconciliation by stable page ID. Never write Git markers into
//! the notebook. A conflict copy is a first-class, editable and synced note.
use super::{validate_snapshot, Snapshot};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    process::Command,
};
use uuid::Uuid;

fn field<T: Eq + Clone>(base: &T, local: &T, remote: &T, conflict: &mut bool) -> T {
    if local == base {
        remote.clone()
    } else if remote == base || local == remote {
        local.clone()
    } else {
        *conflict = true;
        remote.clone()
    }
}

fn body(base: &str, local: &str, remote: &str) -> io::Result<Option<String>> {
    if local == base {
        return Ok(Some(remote.into()));
    }
    if remote == base || local == remote {
        return Ok(Some(local.into()));
    }
    let dir = tempfile::tempdir()?;
    for (name, s) in [("local", local), ("ancestor", base), ("remote", remote)] {
        use std::io::Write;
        let mut file = fs::OpenOptions::new();
        file.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            file.mode(0o600);
        }
        file.open(dir.path().join(name))?.write_all(s.as_bytes())?;
    }
    let out = Command::new("git")
        .current_dir(dir.path())
        .args(["merge-file", "-p", "local", "ancestor", "remote"])
        .output()?;
    match out.status.code() {
        Some(0) => Ok(Some(
            String::from_utf8(out.stdout).map_err(io::Error::other)?,
        )),
        Some(1..=127) => Ok(None),
        _ => Err(io::Error::other("git merge-file failed")),
    }
}

pub(super) fn reconcile(
    base: &Snapshot,
    local: &Snapshot,
    remote: &Snapshot,
) -> io::Result<(Snapshot, usize)> {
    if local == remote {
        return Ok((local.clone(), 0));
    }
    let contains_all = |s: &Snapshot| base.bodies.keys().all(|id| s.bodies.contains_key(id));
    if base == local && contains_all(remote) {
        return Ok((remote.clone(), 0));
    }
    if base == remote && contains_all(local) {
        return Ok((local.clone(), 0));
    }
    let mut merged = Snapshot::default();
    let map = |s: &Snapshot| {
        s.pages
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id.clone(), i))
            .collect::<HashMap<_, _>>()
    };
    let b = map(base);
    let l = map(local);
    let r = map(remote);
    // Keep a one-sided reorder, even when the other side edited text or
    // added pages. Simultaneous competing orders converge on the remote.
    let common = |s: &Snapshot| {
        s.pages
            .iter()
            .filter(|p| b.contains_key(&p.id) && l.contains_key(&p.id) && r.contains_key(&p.id))
            .map(|p| p.id.clone())
            .collect::<Vec<_>>()
    };
    let (first, second) = if common(local) != common(base) && common(remote) == common(base) {
        (local, remote)
    } else {
        (remote, local)
    };
    let mut copies = Vec::new();
    let mut seen = HashSet::new();
    for p in first.pages.iter().chain(&second.pages) {
        let id = &p.id;
        if !seen.insert(id) {
            continue;
        }
        let ancestor = b.get(id).map(|&i| &base.pages[i]);
        let ours = l.get(id).map(|&i| &local.pages[i]);
        let theirs = r.get(id).map(|&i| &remote.pages[i]);
        let (page, text) = match (ancestor, ours, theirs) {
            (Some(a), Some(x), Some(y)) => {
                let left = &local.bodies[id];
                let right = &remote.bodies[id];
                // Keep the actual deletion intact, including branch membership.
                // Put a simultaneous live edit in a separate, visible page.
                if !a.archived && x.archived != y.archived {
                    let (deleted, original, live, edit) = if x.archived {
                        (x, left, y, right)
                    } else {
                        (y, right, x, left)
                    };
                    if live != a || *edit != base.bodies[id] {
                        copies.push((live, edit));
                    }
                    (deleted.clone(), original.clone())
                } else {
                    let mut conflict = false;
                    let mut result = y.clone();
                    result.title = field(&a.title, &x.title, &y.title, &mut conflict);
                    result.icon = field(&a.icon, &x.icon, &y.icon, &mut conflict);
                    result.parent = field(&a.parent, &x.parent, &y.parent, &mut conflict);
                    // If both machines deleted this page, prefer the remote
                    // timestamp instead of creating live duplicates.
                    if y.archived == a.archived && y.trash == a.trash {
                        result.archived = x.archived;
                        result.trash = x.trash.clone();
                    }
                    let combined = body(&base.bodies[id], left, right)?;
                    if conflict || combined.is_none() {
                        copies.push((x, left));
                    }
                    (result, combined.unwrap_or_else(|| right.clone()))
                }
            }
            (None, Some(x), Some(y)) => {
                if x != y || local.bodies[id] != remote.bodies[id] {
                    copies.push((x, &local.bodies[id]));
                }
                (y.clone(), remote.bodies[id].clone())
            }
            (a, _, _) => {
                let value = if ours.is_some() {
                    &local.bodies[id]
                } else {
                    &remote.bodies[id]
                };
                if let Some(a) = a {
                    // It existed at our common base and vanished from a
                    // complete snapshot. An offline client can miss the
                    // entire 30-day Trash period. Do not resurrect that ID.
                    // Preserve any concurrent edit as a new visible page.
                    if a != p || *value != base.bodies[id] {
                        copies.push((p, value));
                    }
                    continue;
                }
                (p.clone(), value.clone())
            }
        };
        merged.pages.push(page);
        merged.bodies.insert(id.clone(), text);
    }
    let mut conflicts = copies.len();
    for (original, text) in copies {
        let mut copy = original.clone();
        copy.id = Uuid::new_v4().to_string();
        copy.title.push_str(" (sync conflict)");
        copy.archived = false;
        copy.trash = None;
        merged.bodies.insert(copy.id.clone(), text.clone());
        merged.pages.push(copy);
    }
    // Valid independent moves can create a cycle or put a newly written
    // child inside a deleted branch. Keep these pages reachable at Root.
    let ids = map(&merged);
    for i in 0..merged.pages.len() {
        if merged.pages[i].archived {
            if merged.pages[i]
                .parent
                .as_ref()
                .is_some_and(|id| !ids.contains_key(id))
            {
                merged.pages[i].parent = None;
            }
            continue;
        }
        let mut at = i;
        let mut path = HashSet::new();
        while let Some(parent) = &merged.pages[at].parent {
            if let Some(&j) = ids.get(parent) {
                if !merged.pages[j].archived && path.insert(j) {
                    at = j;
                    continue;
                }
            }
            merged.pages[at].parent = None;
            conflicts += 1;
            break;
        }
    }
    validate_snapshot(&merged)?;
    Ok((merged, conflicts))
}
