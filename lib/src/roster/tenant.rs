//! What lives in a hosted session, and how it starts again.

use crate::agent::AgentKind;
use crate::agent_runtime::AgentRuntime;
use crate::holds::Holds;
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

/// The opening prompt of a session whose turn was over while a command or
/// monitor of it still ran. A resume alone leaves it waiting for a report
/// that never comes.
pub const COMMANDS_STOPPED: &str = "\
hal started this session again: the tmux server that hosted it stopped, and \
the commands and monitors you left running stopped with it. None of them will \
report to you. Check how far each one got, then start again only what you \
still need.";

/// What an agent loses with its server, beside the process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Interrupted {
    /// The turn it was in the middle of.
    Turn,
    /// The commands and monitors that outlived its turn.
    Commands,
}

impl Interrupted {
    fn of(session: &SessionInfo) -> Option<Self> {
        match session.state {
            SessionState::Processing => Some(Self::Turn),
            SessionState::Background => Some(Self::Commands),
            _ => None,
        }
    }

    /// What the agent is told when it starts again.
    fn notice(self) -> &'static str {
        match self {
            Self::Turn => CONTINUE,
            Self::Commands => COMMANDS_STOPPED,
        }
    }
}

/// What a hosted session runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Tenant {
    Agent {
        /// The configured agent (or account) it runs as.
        agent: String,
        provider: AgentKind,
        resume: SessionTarget,
        /// What was under way when last seen; `None` when nothing was, and
        /// in a roster written before hal kept this.
        #[serde(default)]
        interrupted: Option<Interrupted>,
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
            interrupted: Interrupted::of(session),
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

    /// Start it again in `cwd`; returns the new tmux session's name. An agent
    /// that was interrupted is told so, if its CLI takes an opening prompt
    /// with a resume — hal-code's does not. The prompt is an argument, not
    /// keys, so it can neither answer a dialog nor join a draft.
    pub fn start(&self, cwd: &str, runtime: &dyn AgentRuntime) -> io::Result<String> {
        match self {
            Tenant::Agent {
                agent,
                provider,
                resume,
                interrupted,
                ..
            } => {
                let prompt = interrupted
                    .filter(|_| *provider != AgentKind::Harness)
                    .map(Interrupted::notice);
                runtime.spawn_session(agent, cwd, Some(resume.clone()), prompt, None, false)
            }
            Tenant::Terminal => runtime.spawn_terminal(cwd),
        }
    }

    /// The same tenant once it started again: it was told what it lost, so a
    /// second loss does not tell it twice.
    pub fn restarted(&self) -> Tenant {
        let mut tenant = self.clone();
        if let Tenant::Agent { interrupted, .. } = &mut tenant {
            *interrupted = None;
        }
        tenant
    }

    /// Say nothing about lost commands to a session the user put on hold: it
    /// starts again and stays quiet until the user comes back to it.
    pub fn respect(&mut self, holds: &Holds) {
        if let Tenant::Agent {
            resume: SessionTarget::Resume(id),
            interrupted: interrupted @ Some(Interrupted::Commands),
            ..
        } = self
        {
            if holds.contains(id) {
                *interrupted = None;
            }
        }
    }
}
