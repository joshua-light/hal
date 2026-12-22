//! Who runs the persistent agents: one hal at a time.
//!
//! `state.json` survives two writers, but two supervisors both see the same
//! poll output and the same due interval, and each pays for a run. The lock
//! is the kernel's, so a hub that crashes leaves its duty behind at once.

use crate::persist::try_lock_exclusive;
use crate::platform::paths::hal_home;
use std::fs::File;
use std::io;

/// Held by the process that supervises the agents, for as long as it does.
/// [`super::supervisor`] runs no agent without it.
pub struct Duty {
    _lock: File,
}

impl Duty {
    /// The duty, or `None` while another hal has it.
    pub fn take() -> io::Result<Option<Self>> {
        let home = hal_home().ok_or_else(|| io::Error::other("no home directory"))?;
        std::fs::create_dir_all(&home)?;
        let lock = try_lock_exclusive(&home.join("supervisor.lock"))?;
        Ok(lock.map(|lock| Self { _lock: lock }))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn one_at_a_time_and_free_once_dropped() {
        crate::test_util::with_temp_home(|| {
            let duty = Duty::take().unwrap();
            assert!(duty.is_some());
            assert!(Duty::take().unwrap().is_none(), "another has it");

            // A process another test starts holds a copy of the lock until it
            // execs, so the first look may still find it taken.
            drop(duty);
            let freed = (0..500).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(10));
                Duty::take().unwrap().is_some()
            });
            assert!(freed, "free once dropped");
        });
    }
}
