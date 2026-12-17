//! The live tmux server and the sessions it hosts, read in one go.

use crate::platform::mux;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io;

/// One life of a tmux server: its pid and the second it started. A server
/// that restarts is a new one, even if the OS hands it the same pid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    pid: u32,
    started: u64,
}

/// The server that runs now and the names of the sessions it hosts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Census {
    pub server: Server,
    sessions: HashSet<String>,
}

/// Each session's line: the server first, so every line says which server
/// answered it.
const FORMAT: &str = "#{pid} #{start_time} #{session_name}";

impl Census {
    /// Ask tmux. `Ok(None)` when no server runs; an error when tmux answered
    /// something else, so a caller never takes "can't tell" for "nothing".
    pub fn take() -> io::Result<Option<Census>> {
        let Some(lines) = mux::list_sessions_as(FORMAT)? else {
            return Ok(None);
        };
        // A server with no sessions answers `list-sessions` with nothing, so
        // it has to be asked who it is.
        if lines.is_empty() {
            let Some(line) = mux::server_as("#{pid} #{start_time}")? else {
                return Ok(None);
            };
            return Self::parse(&[format!("{line} ")]).map(Some);
        }
        Self::parse(&lines).map(Some)
    }

    pub fn hosts(&self, tmux: &str) -> bool {
        self.sessions.contains(tmux)
    }

    /// The census in `lines` of [`FORMAT`]. A line without a session name
    /// stands for the server alone.
    fn parse(lines: &[String]) -> io::Result<Census> {
        let mut census: Option<Census> = None;
        for line in lines {
            let (server, name) = parse_line(line).ok_or_else(|| {
                io::Error::other(format!("tmux census: unreadable line {line:?}"))
            })?;
            let census = census.get_or_insert_with(|| Census {
                server,
                sessions: HashSet::new(),
            });
            if census.server != server {
                return Err(io::Error::other(
                    "tmux census: the server changed mid-answer",
                ));
            }
            if !name.is_empty() {
                census.sessions.insert(name.to_string());
            }
        }
        census.ok_or_else(|| io::Error::other("tmux census: no answer"))
    }
}

fn parse_line(line: &str) -> Option<(Server, &str)> {
    let mut fields = line.splitn(3, ' ');
    let pid = fields.next()?.parse().ok()?;
    let started = fields.next()?.parse().ok()?;
    Some((Server { pid, started }, fields.next()?))
}

#[cfg(test)]
pub(super) fn census(pid: u32, sessions: &[&str]) -> Census {
    Census {
        server: Server { pid, started: 1 },
        sessions: sessions.iter().map(|s| s.to_string()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(raw: &[&str]) -> Vec<String> {
        raw.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn every_session_is_read_with_its_server() {
        let census = Census::parse(&lines(&["7 100 hal-1", "7 100 hal-sh-2"])).unwrap();

        assert_eq!(
            census.server,
            Server {
                pid: 7,
                started: 100
            }
        );
        assert!(census.hosts("hal-1"));
        assert!(census.hosts("hal-sh-2"));
    }

    #[test]
    fn an_empty_server_hosts_nothing() {
        let census = Census::parse(&lines(&["7 100 "])).unwrap();

        assert_eq!(
            census.server,
            Server {
                pid: 7,
                started: 100
            }
        );
        assert!(!census.hosts(""));
    }

    #[test]
    fn a_server_that_changed_mid_answer_is_no_census() {
        assert!(Census::parse(&lines(&["7 100 hal-1", "8 200 hal-2"])).is_err());
    }

    // psmux ignores `-F` formats; its own lines must not read as a server.
    #[test]
    fn an_unreadable_line_is_no_census() {
        assert!(Census::parse(&lines(&["hal-1: 1 windows (created …)"])).is_err());
    }
}
