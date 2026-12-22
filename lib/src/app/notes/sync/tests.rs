//! Real Git round trips, isolated from the user's home and network.
use super::super::store::Library;
use super::*;
use std::process::Command;
use tempfile::{tempdir, TempDir};

struct Pair {
    dir: TempDir,
    config: NotesConfig,
}
impl Pair {
    fn new() -> Self {
        let dir = tempdir().unwrap();
        let path = dir.path().join("repo with spaces.git");
        assert!(Command::new("git")
            .args(["init", "--quiet", "--bare"])
            .arg(&path)
            .status()
            .unwrap()
            .success());
        Self {
            dir,
            config: NotesConfig {
                repo: path.to_str().unwrap().into(),
                ..Default::default()
            },
        }
    }
    fn home(&self, user: &str) -> std::path::PathBuf {
        self.dir.path().join(user)
    }
    fn library(&self, user: &str) -> Library {
        Library::load(self.home(user).join("notes")).unwrap()
    }
    fn sync(&self, user: &str) -> Report {
        self.try_sync(user).unwrap()
    }
    /// Again while deferred, as the scheduler does: a process another test
    /// starts holds a copy of the lock until it execs.
    fn try_sync(&self, user: &str) -> io::Result<Report> {
        loop {
            let mut report = Report::default();
            cycle(&self.home(user), &self.config, &mut report)?;
            if !report.deferred {
                return Ok(report);
            }
        }
    }
    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(&self.config.repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
    fn add(&self, user: &str, title: &str, body: &str) {
        let mut lib = self.library(user);
        let i = lib.pages.len();
        lib.update(i, Page::new(title.into(), None)).unwrap();
        lib.write(i, body).unwrap();
    }
}
#[test]
fn first_push_fetch_only_tracked_pages_and_no_empty_commits() {
    let p = Pair::new();
    p.add("a", "My note", "hello 世界");
    fs::write(p.home("a").join("notes/x.draft.md"), "private").unwrap();
    assert!(p.sync("a").pushed);
    let names = p.git(&["ls-tree", "-r", "--name-only", "main"]);
    assert_eq!(names.lines().count(), 2);
    assert!(names.contains("hal-notes/tree.json"));
    assert!(p.sync("b").pulled);
    assert_eq!(p.library("b").bodies, ["hello 世界"]);
    assert!(!p.sync("b").pushed);
    assert_eq!(p.git(&["rev-list", "--count", "main"]).trim(), "1");
}
#[test]
fn concurrent_edits_merge_and_conflicts_preserve_both_versions() {
    let p = Pair::new();
    p.add("a", "First", "a\nb\nc\nd\n");
    p.sync("a");
    p.sync("b");
    let mut a = p.library("a");
    let mut b = p.library("b");
    a.write(0, "A\nb\nc\nd\n").unwrap();
    b.write(0, "a\nb\nc\nD\n").unwrap();
    let mut renamed = a.pages[0].clone();
    renamed.title = "Renamed".into();
    a.update(0, renamed).unwrap();
    let mut icon = b.pages[0].clone();
    icon.icon = '*';
    b.update(0, icon).unwrap();
    p.sync("a");
    assert_eq!(p.sync("b").conflicts, 0);
    p.sync("a");
    let mut a = p.library("a");
    assert_eq!(a.bodies, ["A\nb\nc\nD\n"]);
    assert_eq!(a.pages[0].title, "Renamed");
    assert_eq!(a.pages[0].icon, '*');
    a.write(0, "mine").unwrap();
    p.library("b").write(0, "theirs").unwrap();
    p.sync("a");
    assert_eq!(p.sync("b").conflicts, 1);
    p.sync("a");
    assert_eq!(p.library("a").bodies, ["mine", "theirs"]);
    assert!(p.library("a").pages[1].title.contains("sync conflict"));
    assert!(!p.sync("b").pushed);
}
#[test]
fn offline_changes_retry_and_delete_vs_edit_keeps_a_visible_copy() {
    let p = Pair::new();
    p.add("a", "Page", "before");
    p.sync("a");
    p.sync("b");
    let gone = p.home("gone");
    fs::rename(&p.config.repo, &gone).unwrap();
    p.library("b").write(0, "offline").unwrap();
    assert!(p.try_sync("b").is_err());
    fs::rename(gone, &p.config.repo).unwrap();
    p.library("a").trash(0, persist::now_unix_secs()).unwrap();
    p.sync("a");
    assert_eq!(p.sync("b").conflicts, 1);
    p.sync("a");
    let a = p.library("a");
    assert!(a.pages[0].archived);
    assert!(!a.pages[1].archived);
    assert_eq!(a.bodies[1], "offline");
}

#[test]
fn editor_defers_remote_changes_and_first_sync_combines_notebooks() {
    let p = Pair::new();
    p.add("a", "A", "from A");
    p.add("b", "B", "from B");
    p.sync("a");
    let mut report = Report::default();
    report.editing.store(true, Ordering::Release);
    cycle(&p.home("b"), &p.config, &mut report).unwrap();
    assert!(report.deferred);
    assert_eq!(p.library("b").bodies, ["from B"]);
    p.sync("b");
    p.sync("a");
    assert_eq!(p.library("a").bodies, ["from A", "from B"]);
    p.library("a").reorder(1, true).unwrap();
    p.sync("a");
    p.sync("b");
    assert_eq!(p.library("b").bodies, ["from B", "from A"]);
}

#[test]
fn hierarchy_trash_restore_and_expiration_round_trip() {
    let p = Pair::new();
    p.add("a", "Root", "root");
    let mut a = p.library("a");
    a.update(1, Page::new("Child".into(), Some(a.pages[0].id.clone())))
        .unwrap();
    p.sync("a");
    p.sync("b");
    assert_eq!(p.library("b").parent(1), Some(0));
    a.trash(0, persist::now_unix_secs()).unwrap();
    p.sync("a");
    p.sync("b");
    let mut b = p.library("b");
    assert!(b.pages.iter().all(|page| page.archived));
    b.restore(0).unwrap();
    p.sync("b");
    p.sync("a");
    assert_eq!(p.library("a").pages, b.pages);
    b.trash(0, 1).unwrap();
    p.sync("b");
    assert!(p.library("b").pages.is_empty());
    p.sync("b");
    p.sync("a");
    assert!(p.library("a").pages.is_empty());
    assert_eq!(
        p.git(&["ls-tree", "-r", "--name-only", "main"]).trim(),
        "hal-notes/tree.json"
    );
}

#[test]
fn existing_repository_files_survive_and_rewinds_are_rejected() {
    let mut p = Pair::new();
    p.config.branch = "custom/notes".into();
    // A pre-existing commit on the chosen branch unrelated to hal.
    let work = p.home("work");
    fs::create_dir_all(&work).unwrap();
    let cmd = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(&work)
            .args([
                "-c",
                "user.name=hal-test",
                "-c",
                "user.email=test@hal.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    cmd(&["init", "--quiet"]);
    fs::write(work.join("README"), "keep me").unwrap();
    cmd(&["add", "README"]);
    cmd(&["commit", "-qm", "seed"]);
    cmd(&["push", &p.config.repo, "HEAD:refs/heads/custom/notes"]);
    let first = p.git(&["rev-parse", "custom/notes"]);
    p.add("a", "My page", "data");
    p.sync("a");
    assert_eq!(p.git(&["show", "custom/notes:README"]), "keep me");
    p.git(&["update-ref", "refs/heads/custom/notes", first.trim()]);
    assert!(p.try_sync("a").is_err());
    assert_eq!(p.library("a").bodies, ["data"]);
    assert_eq!(p.git(&["rev-parse", "custom/notes"]), first);
}
#[cfg(unix)]
#[test]
fn symlinks_are_not_uploaded() {
    let p = Pair::new();
    p.add("a", "Page", "body");
    let path = p
        .home("a")
        .join("notes")
        .join(format!("{}.md", p.library("a").pages[0].id));
    fs::remove_file(&path).unwrap();
    let other = p.home("private");
    fs::write(&other, "secret").unwrap();
    std::os::unix::fs::symlink(other, path).unwrap();
    assert!(p.try_sync("a").is_err());
    assert!(p.git(&["for-each-ref"]).is_empty());
}

#[test]
fn push_races_never_force_the_branch_and_the_next_cycle_converges() {
    let p = Pair::new();
    p.add("a", "One", "start");
    p.sync("a");
    p.sync("b");
    let b = git::Git::open(&p.home("b").join("notes-sync"), &p.config).unwrap();
    let tip = b.base().unwrap();
    let old = b.read(tip.as_deref(), true).unwrap();
    p.add("b", "Second", "from b");
    let local = read_local(&p.home("b").join("notes")).unwrap();
    let candidate = b.commit(tip.as_deref(), &old, &local).unwrap();
    p.add("a", "Third", "from a");
    p.sync("a");
    let head = p.git(&["rev-parse", "main"]);
    assert!(b.push(&candidate).is_err());
    assert_eq!(head, p.git(&["rev-parse", "main"]));
    p.sync("b");
    p.sync("a");
    let mut bodies = p.library("a").bodies;
    assert_eq!(bodies, p.library("b").bodies);
    bodies.sort();
    assert_eq!(bodies, ["from a", "from b", "start"]);
}

#[test]
fn sync_requires_explicit_configuration() {
    let cfg: crate::config::Config = toml::from_str("").unwrap();
    assert!(cfg.notes.repo.is_empty());
    let cfg: crate::config::Config =
        toml::from_str("[notes]\nrepo='git@example.com:me/private.git'\n").unwrap();
    assert_eq!(cfg.notes.sync_interval_secs, 60);
    assert_eq!(cfg.notes.branch, "main");
    let dir = tempdir().unwrap();
    for repo in [
        "-u",
        "http://insecure",
        "https://user:token@example.org/test.git",
    ] {
        let config = NotesConfig {
            repo: repo.into(),
            ..Default::default()
        };
        assert!(git::Git::open(dir.path(), &config).is_err());
    }
}
