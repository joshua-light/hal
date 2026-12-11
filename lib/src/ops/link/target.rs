use std::path::{Path, PathBuf};
use std::process::Command;

use super::chore::chore_kind;
use crate::agent::AgentConfig;
use crate::bookmarks::Bookmarks;
use crate::link::{Chore, Link, PullRequestUrl, ReviewLink, TaskLink};
use crate::ops::OpError;
use crate::platform::paths::expand_home;
use crate::sessions::scanner;
use crate::tasks::store::{self, TaskState};
use crate::{config, send};

/// Where a link lands, resolved without side effects: the folder the session
/// starts in, the name and prompt it starts with, and the agent that runs
/// it. This is what `--dry-run` prints.
pub struct LinkTarget {
    pub cwd: PathBuf,
    pub title: String,
    pub prompt: String,
    pub agent_id: String,
    /// What resolving read on the way: the agent behind `agent_id`, and a
    /// task link's card. [`open`](super::open) acts on these same values
    /// rather than reading them again, so a card or registry edited in
    /// between cannot make it act on something the checks never saw.
    pub(super) agent: AgentConfig,
    pub(super) card: Option<TaskState>,
}

/// The live session a hand-over for `task` would replace, if any.
pub fn session_to_supersede(task: &TaskLink) -> Result<Option<String>, OpError> {
    let target = self::target(&Link::Task(task.clone()), None)?;
    Ok(target
        .card
        .as_ref()
        .and_then(|card| live_session_in(card, &target.cwd, send::tmux_session_exists)))
}

/// Resolve `link` to its [`LinkTarget`] without spawning anything.
pub fn target(link: &Link, agent: Option<&str>) -> Result<LinkTarget, OpError> {
    let agent_id = agent
        .map(str::to_string)
        .unwrap_or_else(|| config::get().default_session_agent_id());
    let agent = config::get()
        .agent(&agent_id)
        .ok_or_else(|| OpError::Usage(format!("unknown agent id: {}", agent_id)))?;

    match link {
        Link::Review(review) => review_target(review, agent),
        Link::Fix(fix) => chore_target(fix, agent),
        Link::MergeTarget(merge) => chore_target(merge, agent),
        Link::Task(task) => {
            let card = board_card(task.id.as_str())?;
            let cwd = task
                .dir
                .clone()
                .map(|d| expand_home(&d.to_string_lossy()))
                .or_else(|| card.cwd.as_deref().map(PathBuf::from))
                .ok_or_else(|| {
                    OpError::Usage(format!(
                        "task {} has no recorded cwd — add `&dir=<path>` to the link",
                        task.id
                    ))
                })?;
            if !cwd.is_dir() {
                return Err(OpError::NotFound(format!(
                    "not a directory: {}",
                    cwd.display()
                )));
            }
            if task.is_handover() {
                without_a_delta(&card)?;
                without_a_verification_role(task, card.kind.as_deref())?;
            }
            Ok(LinkTarget {
                cwd,
                title: card.session_title(),
                prompt: task.prompt(&crate::tasks::brief(&card)),
                agent_id,
                agent,
                card: Some(card),
            })
        }
    }
}

/// Where a review lands: the local checkout of the repository the URL names
/// when the hub knows one, else the home directory. A pull request is
/// reviewable without a working tree — the diff, the files and the comments
/// all come from the server — so a repository nobody has cloned here is
/// reviewed from the pull request alone, and the prompt says so.
fn review_target(review: &ReviewLink, agent: AgentConfig) -> Result<LinkTarget, OpError> {
    let checkout = checkout_for(&review.pr);
    let prompt = match checkout {
        Some(_) => review.prompt(),
        None => review.prompt_without_checkout(),
    };
    let cwd = checkout.or_else(dirs::home_dir).ok_or_else(|| {
        OpError::NotFound("no checkout of the repository and no home directory".to_string())
    })?;
    Ok(LinkTarget {
        cwd,
        title: review.session_title(),
        prompt,
        agent_id: agent.id.clone(),
        agent,
        card: None,
    })
}

/// Where a chore lands: the local checkout of the repository the URL names,
/// found among the folders the hub knows. Unlike a review, a chore writes,
/// commits and pushes, so without a working tree there is nothing to do.
fn chore_target(chore: &dyn Chore, agent: AgentConfig) -> Result<LinkTarget, OpError> {
    chore_kind(chore)?;
    let pr = chore.pr();
    let cwd = checkout_for(pr).ok_or_else(|| {
        OpError::NotFound(format!(
            "no known checkout of `{}` — bookmark the checkout, or the folder it sits in, in hal and retry",
            pr.repo()
        ))
    })?;
    Ok(LinkTarget {
        cwd,
        title: chore.session_title(),
        prompt: chore.prompt(),
        agent_id: agent.id.clone(),
        agent,
        card: None,
    })
}

/// No hand-over without a Delta. The session that hands a card to the next
/// role must have written down what the conversation added to the
/// Description — if only `Delta: none` — and a card with no note has not
/// said even that. The rule lives here so every role link, from any caller, passes
/// the same gate.
pub(super) fn without_a_delta(card: &TaskState) -> Result<(), OpError> {
    if crate::ops::task::notes_of(card).is_empty() {
        return Err(OpError::conflict_with_recipe(
            format!(
                "no hand-over without a Delta: card {} has no note",
                card.task_id
            ),
            format!(
                "hal board note --task {} --text 'Delta: none — the Description is the contract.'",
                card.task_id
            ),
        ));
    }
    Ok(())
}

/// No hand-over to a role the kind does not have. Only the kinds in
/// `[tasks].handover_kinds` are worked by two sessions; every other kind has
/// the one session, which tests its own candidate and opens the pull request
/// itself. A verification link for one of those is a link nobody can honour,
/// so it is refused here rather than spawning a session that reads a brief
/// and finds the work already delivered.
fn without_a_verification_role(task: &TaskLink, filed: Option<&str>) -> Result<(), OpError> {
    let kind = task.kind.as_deref().or(filed);
    if !task.is_verification() || config::get().tasks.hands_over(kind) {
        return Ok(());
    }
    Err(OpError::Usage(format!(
        "{} has no verification role: its implementation session tests what it built and opens the pull request",
        kind.expect("a kind the list does not hold")
    )))
}

/// The board card a task link addresses.
pub(super) fn board_card(task_id: &str) -> Result<TaskState, OpError> {
    store::read_task_state(task_id)
        .map_err(|e| OpError::NotFound(format!("no board task {}: {}", task_id, e)))
}

/// The session `card` already runs in `cwd`, if it has one and it is alive.
/// `alive` is the multiplexer's word on the tmux name; a card can keep a
/// name long after the session behind it is gone.
pub(super) fn live_session_in(
    card: &TaskState,
    cwd: &Path,
    alive: impl Fn(&str) -> bool,
) -> Option<String> {
    let tmux = card.tmux.as_deref()?;
    let same_place = card.cwd.as_deref().is_some_and(|c| Path::new(c) == cwd);
    (same_place && alive(tmux)).then(|| tmux.to_string())
}

/// Search bookmarks, session cwds newest-first, then direct children of
/// bookmarks. A Bitbucket candidate must also have the PR repository as its
/// Git origin.
fn checkout_for(pr: &PullRequestUrl) -> Option<PathBuf> {
    let bookmarks = Bookmarks::load().list();
    let children = bookmarks.iter().flat_map(|b| subfolders(b));
    bookmarks
        .iter()
        .cloned()
        .chain(session_folders())
        .chain(children)
        .filter(|path| is_named(path, pr.repo()) && path.is_dir())
        .find(|path| {
            pr.bitbucket_project().is_none()
                || origin(path).is_some_and(|origin| pr.matches_bitbucket_origin(&origin))
        })
}

fn origin(path: &Path) -> Option<String> {
    if !path.join(".git").exists() {
        return None;
    }
    let output = Command::new("git")
        .args(["remote", "get-url", "origin"])
        .current_dir(path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout)
        .ok()
        .map(|url| url.trim_end().to_owned())
}

fn is_named(path: &Path, name: &str) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case(name))
}

fn session_folders() -> Vec<PathBuf> {
    let mut sessions = scanner::scan_sessions();
    sessions.sort_by_key(|s| std::cmp::Reverse(s.last_activity.unwrap_or(s.started_at)));
    sessions.into_iter().map(|s| PathBuf::from(s.cwd)).collect()
}

/// The entries directly inside `dir`; whether each is a folder is left to
/// the caller, which asks only of the one whose name matches.
fn subfolders(dir: &Path) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::ops::link::tests::card;

    #[cfg(unix)]
    fn link_of(raw: &str) -> Link {
        raw.parse().expect("parse")
    }

    #[cfg(unix)]
    fn checkout(path: &Path, origin: &str) {
        std::fs::create_dir_all(path).expect("checkout folder");
        for args in [
            &["init", "--quiet"][..],
            &["remote", "add", "origin", origin],
        ] {
            let status = Command::new("git")
                .args(args)
                .current_dir(path)
                .status()
                .expect("git");
            assert!(status.success(), "git {args:?}");
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_review_without_a_checkout_runs_from_home() {
        crate::test_util::with_temp_home(|| {
            let link = link_of(
                "hal://review?depth=light&pr=https://bitbucket.example.com/projects/APP/repos/never-cloned/pull-requests/7",
            );
            let target = target(&link, Some("claude")).expect("target");
            assert_eq!(target.cwd, dirs::home_dir().expect("home"));
            assert!(target.prompt.contains("Let's do light review of this PR"));
            assert!(
                target
                    .prompt
                    .contains("no local checkout of `never-cloned`"),
                "{}",
                target.prompt
            );
        });
    }

    #[test]
    #[cfg(unix)]
    fn a_fix_without_a_checkout_is_refused() {
        crate::test_util::with_temp_home(|| {
            let link = link_of(
                "hal://fix?pr=https://bitbucket.example.com/projects/APP/repos/never-cloned/pull-requests/7",
            );
            assert!(matches!(
                target(&link, Some("claude")),
                Err(OpError::NotFound(why)) if why.contains("never-cloned")
            ));
        });
    }

    #[test]
    #[cfg(unix)]
    fn pr_links_skip_a_same_named_checkout_from_another_project() {
        crate::test_util::with_temp_home(|| {
            let git = dirs::home_dir().expect("home").join("git");
            let tools = git.join("tools");
            let gameai = git.join("game-ai");
            let tools_checkout = tools.join("marketplace");
            let gameai_checkout = gameai.join("marketplace");
            checkout(
                &tools_checkout,
                "https://bitbucket.example.com/scm/tools/Marketplace.git",
            );
            checkout(
                &gameai_checkout,
                "ssh://git@bitbucket.example.com:7999/gameai/marketplace.git",
            );
            Bookmarks::load().toggle(tools);
            let pr =
                "https://bitbucket.example.com/projects/GAMEAI/repos/marketplace/pull-requests/13";
            let review = link_of(&format!("hal://review?depth=light&pr={pr}"));
            let fix = link_of(&format!("hal://fix?pr={pr}"));
            let merge = link_of(&format!("hal://merge-target?pr={pr}"));

            let remote_review = target(&review, Some("claude")).expect("review from home");
            assert_eq!(remote_review.cwd, dirs::home_dir().expect("home"));
            assert!(remote_review.prompt.contains("no local checkout"));
            for link in [&fix, &merge] {
                assert!(matches!(
                    target(link, Some("claude")),
                    Err(OpError::NotFound(_))
                ));
            }

            Bookmarks::load().toggle(gameai);
            for link in [&review, &fix, &merge] {
                assert_eq!(
                    target(link, Some("claude")).expect("target").cwd,
                    gameai_checkout
                );
            }

            let tools_pr = pr.replace("/GAMEAI/", "/TOOLS/");
            let tools_review = link_of(&format!("hal://review?depth=light&pr={tools_pr}"));
            assert_eq!(
                target(&tools_review, Some("claude")).expect("target").cwd,
                tools_checkout
            );
        });
    }

    #[test]
    #[cfg(unix)]
    fn a_bookmark_grandchild_is_not_a_checkout() {
        crate::test_util::with_temp_home(|| {
            let git = dirs::home_dir().expect("home").join("git");
            checkout(
                &git.join("team").join("sample-app"),
                "https://bitbucket.example.com/scm/APP/sample-app.git",
            );
            Bookmarks::load().toggle(git);
            let link = link_of(
                "hal://fix?pr=https://bitbucket.example.com/projects/APP/repos/sample-app/pull-requests/32",
            );
            assert!(matches!(
                target(&link, Some("claude")),
                Err(OpError::NotFound(_))
            ));
        });
    }

    #[test]
    #[cfg(unix)]
    fn a_merge_target_without_a_checkout_is_refused() {
        crate::test_util::with_temp_home(|| {
            let link = link_of(
                "hal://merge-target?pr=https://bitbucket.example.com/projects/APP/repos/never-cloned/pull-requests/7",
            );
            assert!(matches!(
                target(&link, Some("claude")),
                Err(OpError::NotFound(why)) if why.contains("never-cloned")
            ));
        });
    }

    #[test]
    #[cfg(unix)]
    fn a_task_link_lands_where_it_says() {
        crate::test_util::with_temp_home(|| {
            let dir = std::env::temp_dir();
            let id = card(None);
            let link: Link = format!("hal://task?id={}&dir={}&kind=basic", id, dir.display())
                .parse()
                .expect("parse");
            let target = target(&link, Some("claude")).expect("target");
            assert_eq!(target.cwd, dir);
            // The brief follows the command: the description, then where
            // the card's files are.
            let md = crate::tasks::store::task_md_file("tk-1").unwrap();
            assert_eq!(
                target.prompt,
                format!(
                    "/task --task tk-1 --kind basic Semantic Linter\n\nTask file: {}",
                    md.display()
                )
            );
            assert_eq!(target.title, "Task: Semantic Linter");
        });
    }

    #[test]
    #[cfg(unix)]
    fn without_a_dir_the_card_says_where_it_lives() {
        crate::test_util::with_temp_home(|| {
            let dir = std::env::temp_dir();
            let id = card(Some(&dir.to_string_lossy()));
            let link: Link = format!("hal://task?id={}", id).parse().expect("parse");
            assert_eq!(target(&link, Some("claude")).expect("target").cwd, dir);
        });
    }

    #[test]
    #[cfg(unix)]
    fn a_role_link_needs_a_note_on_the_card() {
        crate::test_util::with_temp_home(|| {
            let dir = std::env::temp_dir();
            let id = card(None);
            let link: Link = format!(
                "hal://task?id={}&dir={}&role=verification",
                id,
                dir.display()
            )
            .parse()
            .expect("parse");
            assert!(matches!(
                target(&link, Some("claude")),
                Err(OpError::Conflict { .. })
            ));

            crate::ops::task::task_artifact_add_text(&id, "Problem: …", "cli").expect("note");
            let target = target(&link, Some("claude")).expect("target");
            assert!(
                target
                    .prompt
                    .starts_with("/task --task tk-1 --role verification Semantic Linter\n"),
                "{}",
                target.prompt
            );
            assert!(
                target.prompt.contains("\n- note · Problem: …"),
                "{}",
                target.prompt
            );
        });
    }

    #[test]
    #[cfg(unix)]
    fn a_card_with_nowhere_to_run_is_a_usage_error() {
        crate::test_util::with_temp_home(|| {
            card(None);
            let link: Link = "hal://task?id=tk-1".parse().expect("parse");
            assert!(matches!(
                target(&link, Some("claude")),
                Err(OpError::Usage(_))
            ));
        });
    }

    #[test]
    #[cfg(unix)]
    fn an_unknown_card_is_not_found() {
        crate::test_util::with_temp_home(|| {
            let link: Link = "hal://task?id=tk-404".parse().expect("parse");
            assert!(matches!(
                target(&link, Some("claude")),
                Err(OpError::NotFound(_))
            ));
        });
    }

    fn card_with_session(cwd: &str, tmux: Option<&str>) -> TaskState {
        let mut state = TaskState::new("Semantic Linter".into());
        state.cwd = Some(cwd.into());
        state.tmux = tmux.map(str::to_string);
        state
    }

    #[test]
    fn a_live_session_in_the_same_place_is_the_link_target() {
        let card = card_with_session("/g/sample", Some("hal-1"));
        assert_eq!(
            live_session_in(&card, Path::new("/g/sample"), |_| true),
            Some("hal-1".into())
        );
    }

    #[test]
    fn a_link_to_another_place_starts_fresh() {
        let card = card_with_session("/g/hal", Some("hal-1"));
        assert_eq!(
            live_session_in(&card, Path::new("/g/sample"), |_| true),
            None
        );
    }

    #[test]
    fn a_dead_or_missing_session_starts_fresh() {
        let dead = card_with_session("/g/sample", Some("hal-1"));
        assert_eq!(
            live_session_in(&dead, Path::new("/g/sample"), |_| false),
            None
        );
        let none = card_with_session("/g/sample", None);
        assert_eq!(
            live_session_in(&none, Path::new("/g/sample"), |_| true),
            None
        );
    }

    #[test]
    fn folder_name_match_is_case_insensitive_and_exact() {
        let p = Path::new("/g/company/apps/sample-project");
        assert!(is_named(p, "sample-project"));
        assert!(is_named(p, "Sample-Project"));
        assert!(!is_named(p, "sample"));
        assert!(!is_named(p, "project"));
    }
}
