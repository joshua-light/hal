//! What lives in a hosted session, and how it starts again.

use crate::agent::AgentKind;
use crate::agent_runtime::AgentRuntime;
use crate::models::{SessionInfo, SessionKind, SessionState};
use crate::platform::paths;
use crate::spawn::SessionTarget;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::PathBuf;

/// The opening prompt of a session that was in the middle of a turn when it
/// was lost. A resume alone leaves it waiting, its turn cut short.
pub const CONTINUE: &str = "\
hal started this session again: the tmux server that hosted it stopped while \
you were working, and your last turn was cut short. Check what your last \
action did before you repeat it, then continue where you stopped.";

/// What a hosted session runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Tenant {
    Agent {
        /// The configured agent (or account) it runs as.
        agent: String,
        provider: AgentKind,
        resume: SessionTarget,
        /// In the middle of a turn when last seen.
        working: bool,
        /// The Claude home of the hal that saw it, for a Claude session:
        /// only a hal on the same home can resume it. `None` is `~/.claude`.
        claude_home: Option<PathBuf>,
    },
    /// A plain shell. It starts again as a new shell in the same directory.
    Terminal,
}

impl Tenant {
    /// What `session` runs, or `None` when there is nothing to start again:
    /// an agent with no transcript on disk has no conversation to resume.
    pub fn of(session: &SessionInfo) -> Option<Tenant> {
        let SessionKind::Agent(provider) = session.kind else {
            return Some(Tenant::Terminal);
        };
        session.jsonl_path.as_ref()?;
        Some(Tenant::Agent {
            agent: session.agent_id.clone(),
            provider,
            resume: SessionTarget::resuming(session)?,
            working: session.state == SessionState::Processing,
            claude_home: (provider == AgentKind::Claude)
                .then(paths::claude_config_dir)
                .flatten(),
        })
    }

    /// Whether this hal can start it again. A Claude session seen by a hal
    /// on another Claude home waits for that hal.
    pub fn belongs_here(&self) -> bool {
        match self {
            Tenant::Agent {
                provider: AgentKind::Claude,
                claude_home,
                ..
            } => *claude_home == paths::claude_config_dir(),
            _ => true,
        }
    }

    /// Start it again in `cwd`; returns the new tmux session's name. A
    /// session that was working is told to continue, if its CLI takes an
    /// opening prompt with a resume — hal-code's does not.
    pub fn start(&self, cwd: &str, runtime: &dyn AgentRuntime) -> io::Result<String> {
        match self {
            Tenant::Agent {
                agent,
                provider,
                resume,
                working,
                ..
            } => {
                let prompt = (*working && *provider != AgentKind::Harness).then_some(CONTINUE);
                runtime.spawn_session(agent, cwd, Some(resume.clone()), prompt, None, false)
            }
            Tenant::Terminal => runtime.spawn_terminal(cwd),
        }
    }

    /// The same tenant once it started again: its turn is no longer cut
    /// short, so a second loss does not tell it to continue twice.
    pub fn restarted(&self) -> Tenant {
        let mut tenant = self.clone();
        if let Tenant::Agent { working, .. } = &mut tenant {
            *working = false;
        }
        tenant
    }
}
