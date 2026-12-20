//! Git is only a transport. Never check out an untrusted tree, run hooks,
//! or stage the user's notebook directory. Only tracked notebook blobs are
//! imported; unrelated repository paths are left exactly as fetched.
use super::{validate_snapshot, Snapshot};
use crate::config::NotesConfig;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const BASE: &str = "refs/hal/base";
const TREE: &str = "hal-notes/tree.json";
const TIMEOUT: Duration = Duration::from_secs(35);

pub(super) struct Git<'a> {
    dir: PathBuf,
    config: &'a NotesConfig,
}

fn git_error(action: &str) -> io::Error {
    // Git's stderr can contain credentials, URLs and private paths.
    io::Error::other(format!("git {action} failed"))
}

impl<'a> Git<'a> {
    pub fn open(dir: &Path, config: &'a NotesConfig) -> io::Result<Self> {
        let repo = &config.repo;
        if !(repo.starts_with("https://")
            || repo.starts_with("ssh://")
            || repo.starts_with("file://")
            || Path::new(repo).is_absolute()
            || (repo.contains('@') && repo.contains(':') && !repo.contains("::")))
            || repo.starts_with('-')
            || repo.chars().any(char::is_control)
        {
            return Err(io::Error::other(
                "use an HTTPS, SSH or absolute Git repository path",
            ));
        }
        if repo
            .strip_prefix("https://")
            .is_some_and(|url| url.split('/').next().is_some_and(|host| host.contains('@')))
        {
            return Err(io::Error::other(
                "use a Git credential helper, not an embedded HTTPS login",
            ));
        }
        let key = format!("{:x}", Sha256::digest(format!("{repo}\0{}", config.branch)));
        let git = Self {
            dir: dir.join(key),
            config,
        };
        fs::create_dir_all(&git.dir)?;
        if !git.dir.join("HEAD").exists() {
            git.run(&["init", "--bare", "--quiet", "."], b"")?;
        }
        git.run(&["check-ref-format", &git.branch()], b"")
            .map_err(|_| io::Error::other("invalid notes.branch"))?;
        Ok(git)
    }
    fn branch(&self) -> String {
        format!("refs/heads/{}", self.config.branch)
    }
    fn command(&self) -> Command {
        let mut cmd = Command::new("git");
        cmd.current_dir(&self.dir)
            .args([
                "-c",
                "core.hooksPath=disabled-hooks",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "credential.interactive=false",
            ])
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ALLOW_PROTOCOL", "file:ssh:https")
            .env(
                "GIT_SSH_COMMAND",
                "ssh -o BatchMode=yes -o ConnectTimeout=12",
            )
            .env("GIT_AUTHOR_NAME", "hal Notes")
            .env("GIT_AUTHOR_EMAIL", "notes@hal.invalid")
            .env("GIT_COMMITTER_NAME", "hal Notes")
            .env("GIT_COMMITTER_EMAIL", "notes@hal.invalid")
            .stderr(Stdio::null())
            .stdin(Stdio::null());
        for var in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_COMMON_DIR",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_NAMESPACE",
            "GIT_ASKPASS",
        ] {
            cmd.env_remove(var);
        }
        cmd
    }
    fn run(&self, args: &[&str], data: &[u8]) -> io::Result<Vec<u8>> {
        let mut cmd = self.command();
        cmd.args(args);
        if !data.is_empty() {
            let mut input = tempfile::tempfile()?;
            input.write_all(data)?;
            input.rewind()?;
            cmd.stdin(input);
        }
        let out = cmd.output()?;
        if !out.status.success() {
            return Err(git_error(args[0]));
        }
        Ok(out.stdout)
    }
    fn oid(&self, args: &[&str], data: &[u8]) -> io::Result<String> {
        let bytes = self.run(args, data)?;
        let id = String::from_utf8_lossy(&bytes).trim().to_owned();
        if id.len() != 40 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(git_error(args[0]));
        }
        Ok(id)
    }
    fn network(&self, args: &[&str]) -> io::Result<Option<String>> {
        let mut out = tempfile::tempfile()?;
        let mut cmd = self.command();
        cmd.args(args).stdout(out.try_clone()?);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut child = cmd.spawn()?;
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if start.elapsed() > TIMEOUT {
                #[cfg(unix)]
                // SAFETY: the child is still ours and leads its own process group.
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::other("Git connection timed out"));
            }
            std::thread::sleep(Duration::from_millis(30));
        };
        if args[0] == "ls-remote" && status.code() == Some(2) {
            return Ok(None);
        }
        if !status.success() {
            return Err(git_error(args[0]));
        }
        out.rewind()?;
        let mut data = String::new();
        out.read_to_string(&mut data)?;
        Ok(Some(data))
    }
    pub fn base(&self) -> io::Result<Option<String>> {
        let out = self.run(&["for-each-ref", "--format=%(objectname)", BASE], b"")?;
        Ok((!out.is_empty()).then(|| String::from_utf8_lossy(&out).trim().to_string()))
    }
    pub fn remember(&self, oid: &str) -> io::Result<()> {
        self.run(&["update-ref", BASE, oid], b"")?;
        Ok(())
    }
    pub fn fetch(&self, base: Option<&str>) -> io::Result<Option<String>> {
        let branch = self.branch();
        let repo = &self.config.repo;
        let Some(refs) =
            self.network(&["ls-remote", "--exit-code", "--heads", "--", repo, &branch])?
        else {
            return if base.is_some() {
                Err(io::Error::other(
                    "synced branch disappeared; refusing to recreate it",
                ))
            } else {
                Ok(None)
            };
        };
        if let Some(base) = base {
            if refs.split_whitespace().next() == Some(base) {
                return Ok(Some(base.into()));
            }
        }
        self.network(&[
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-recurse-submodules",
            "--",
            repo,
            &branch,
        ])?;
        let head = self.oid(&["rev-parse", "FETCH_HEAD^{commit}"], b"")?;
        if let Some(base) = base {
            self.run(&["merge-base", "--is-ancestor", base, &head], b"")
                .map_err(|_| {
                    io::Error::other("remote history changed; refusing to overwrite it")
                })?;
        }
        Ok(Some(head))
    }
    pub fn push(&self, oid: &str) -> io::Result<()> {
        self.network(&[
            "push",
            "--quiet",
            "--",
            &self.config.repo,
            &format!("{oid}:{}", self.branch()),
        ])?;
        Ok(())
    }
    pub fn read(&self, head: Option<&str>, require_outline: bool) -> io::Result<Snapshot> {
        let Some(head) = head else {
            return Ok(Snapshot::default());
        };
        let tree = self.run(&["ls-tree", "-rz", head, "--", "hal-notes"], b"")?;
        if tree.is_empty() {
            if require_outline {
                return Err(io::Error::other(
                    "remote hal-notes/ is missing; refusing to delete local notes",
                ));
            }
            return Ok(Snapshot::default());
        }
        let mut paths = Vec::new();
        let mut ids = String::new();
        let invalid = || io::Error::other("invalid remote hal-notes/ tree");
        for entry in tree.split(|&b| b == 0).filter(|r| !r.is_empty()) {
            let (meta, path) = std::str::from_utf8(entry)
                .map_err(|_| invalid())?
                .split_once('\t')
                .ok_or_else(invalid)?;
            let oid = meta.strip_prefix("100644 blob ").ok_or_else(invalid)?;
            paths.push(path);
            ids.push_str(oid);
            ids.push('\n');
        }
        // Batch reads avoid one Git process per page on every poll.
        let blobs = self.run(&["cat-file", "--batch"], ids.as_bytes())?;
        let mut data = blobs.as_slice();
        let mut pages = None;
        let mut bodies = BTreeMap::new();
        for path in paths {
            let nl = data.iter().position(|&c| c == b'\n').ok_or_else(invalid)?;
            let size = std::str::from_utf8(&data[..nl])
                .ok()
                .and_then(|s| s.split_whitespace().last()?.parse::<usize>().ok())
                .ok_or_else(invalid)?;
            data = &data[nl + 1..];
            let body = data.get(..size).ok_or_else(invalid)?;
            data = data.get(size + 1..).ok_or_else(invalid)?;
            if path == TREE {
                pages = Some(serde_json::from_slice(body)?);
            } else {
                let id = path
                    .strip_prefix("hal-notes/")
                    .and_then(|p| p.strip_suffix(".md"))
                    .ok_or_else(invalid)?;
                bodies.insert(
                    id.into(),
                    std::str::from_utf8(body).map_err(|_| invalid())?.to_owned(),
                );
            }
        }
        let snapshot = Snapshot {
            pages: pages.ok_or_else(invalid)?,
            bodies,
        };
        validate_snapshot(&snapshot)?;
        Ok(snapshot)
    }
    pub fn commit(
        &self,
        head: Option<&str>,
        old: &Snapshot,
        next: &Snapshot,
    ) -> io::Result<String> {
        self.run(&["read-tree", head.unwrap_or("--empty")], b"")?;
        let mut changes = String::new();
        for id in old
            .bodies
            .keys()
            .filter(|id| !next.bodies.contains_key(*id))
        {
            changes.push_str(&format!("0 {}\thal-notes/{id}.md\n", "0".repeat(40)));
        }
        let mut stage = |path: &str, body: &[u8]| -> io::Result<()> {
            let oid = self.oid(&["hash-object", "-w", "--stdin"], body)?;
            changes.push_str(&format!("100644 {oid}\t{path}\n"));
            Ok(())
        };
        for (id, body) in &next.bodies {
            if old.bodies.get(id) != Some(body) {
                stage(&format!("hal-notes/{id}.md"), body.as_bytes())?;
            }
        }
        stage(TREE, &serde_json::to_vec_pretty(&next.pages)?)?;
        self.run(&["update-index", "--index-info"], changes.as_bytes())?;
        let tree = self.oid(&["write-tree"], b"")?;
        let mut args = vec!["commit-tree", &tree, "-m", "Sync hal notes"];
        if let Some(parent) = head {
            args.extend(["-p", parent]);
        }
        self.oid(&args, b"")
    }
}
