//! A single background Git job at a time. Coalesce bursts of writes, poll for
//! remote edits while hal runs, and never reload an open editor or picker.
use super::{run, Report};
use crate::{
    app::{App, Tab},
    config::NotesConfig,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

pub struct Scheduler {
    config: NotesConfig,
    next: Instant,
    pending: bool,
    job: Option<mpsc::Receiver<Report>>,
    editing: Arc<AtomicBool>,
    refresh: bool,
}
impl Scheduler {
    pub fn new(config: NotesConfig) -> Self {
        Self {
            config,
            next: Instant::now(),
            pending: false,
            job: None,
            editing: Arc::default(),
            refresh: false,
        }
    }
    pub fn tick(&mut self, app: &mut App) -> bool {
        if self.config.repo.trim().is_empty() {
            return false;
        }
        let mut redraw = false;
        let now = Instant::now();
        let modal = app.notes.modal();
        self.editing.store(modal, Ordering::Release);
        if std::mem::take(&mut app.notes.library.dirty) {
            self.pending = true;
            self.next = now + Duration::from_millis(650);
            app.notes.sync_status = Some("Pending".into());
            redraw = true;
        }
        if let Some(rx) = &self.job {
            let result = match rx.try_recv() {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Empty) => return redraw,
                Err(mpsc::TryRecvError::Disconnected) => Report {
                    error: Some("sync worker stopped".into()),
                    ..Default::default()
                },
            };
            self.job = None;
            if !self.pending {
                self.next =
                    now + Duration::from_secs(self.config.sync_interval_secs.clamp(5, 86400));
            }
            if result.deferred {
                self.pending = true;
                self.next = now + Duration::from_secs(2);
            }
            self.refresh |= result.pulled
                || result.snapshot.as_ref().is_some_and(|snap| {
                    let lib = &app.notes.library;
                    app.current_tab == Tab::Notes
                        && (snap.pages != lib.pages
                            || lib
                                .pages
                                .iter()
                                .zip(&lib.bodies)
                                .any(|(p, b)| snap.bodies.get(&p.id) != Some(b)))
                });
            let label = if let Some(err) = result.error {
                log::warn!("notes sync: {err}");
                if app.current_tab == Tab::Notes {
                    app.set_error(format!("Notes sync: {err} · will retry"));
                }
                format!("Retry: {err}")
            } else if result.conflicts > 0 {
                let summary = format!("{} sync conflict(s) · review notes", result.conflicts);
                app.set_status(summary.clone());
                summary
            } else if self.pending {
                "Pending".into()
            } else {
                format!("Synced {}", chrono::Local::now().format("%H:%M"))
            };
            app.notes.sync_status = Some(label);
            redraw = true;
        }
        if self.refresh && !modal {
            if app.current_tab == Tab::Notes {
                if let Err(e) = app.notes.reload() {
                    app.set_error(format!("Notes: {e}"));
                }
                redraw = true;
            }
            self.refresh = false;
        }
        if !modal && (now >= self.next || (app.should_quit && self.pending)) {
            let (tx, rx) = mpsc::channel();
            let config = self.config.clone();
            let editing = self.editing.clone();
            self.pending = false;
            self.job = Some(rx);
            app.notes.sync_status = Some("Syncing…".into());
            std::thread::spawn(move || {
                let _ = tx.send(run(&config, editing));
            });
            redraw = true;
        }
        redraw
    }

    /// A quick quit after saving should usually finish the push. A slow or
    /// offline host never traps the user; the disk snapshot retries next run.
    pub async fn finish(&mut self, app: &mut App) {
        let until = Instant::now() + Duration::from_secs(2);
        self.tick(app);
        while self.job.is_some() && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(30)).await;
            self.tick(app);
        }
    }
}
