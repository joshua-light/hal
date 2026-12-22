//! Background tasks that feed the event loop. Each one does its blocking work
//! on the tokio blocking pool and reports back as a [`ScanMsg`].

use crate::scan_msg::ScanMsg;
use hal_lib::agent_runtime::SystemAgentRuntime;
use hal_lib::app::Question;
use hal_lib::inbox::{Act, Source};
use hal_lib::platform::notification;
use hal_lib::sessions::{count, scanner, watcher};
use hal_lib::{config, harness, metrics, models, roster, send, spend, usage};
use std::io;
use std::time::Duration;
use tokio::sync::mpsc;

/// Send `msg` to the event loop. False once its receiver is gone: the TUI
/// has exited, so a polling worker should stop instead of scanning on.
async fn publish(tx: &mpsc::Sender<ScanMsg>, msg: ScanMsg) -> bool {
    tx.send(msg).await.is_ok()
}

/// Post a session's question to the desktop, off the event loop: the
/// notifier is a process that takes its time to start.
pub(crate) fn spawn_notification(question: Question) {
    tokio::task::spawn_blocking(move || {
        let title = format!("{} asks", question.session);
        match notification::post(&title, &question.text) {
            Ok(()) => log::info!("notified: {title}"),
            Err(e) => log::warn!("notification: {e}"),
        }
    });
}

/// Poll subscription usage and recent-session counts.
pub(crate) fn spawn_usage(usage_tx: mpsc::Sender<ScanMsg>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(config::get().scan.usage_refresh_interval());
        loop {
            interval.tick().await;
            let (usage_opt, counts) = tokio::task::spawn_blocking(|| {
                (usage::fetch_usage(), count::count_recent_sessions())
            })
            .await
            .unwrap_or((None, count::SessionCounts::default()));
            if !publish(&usage_tx, ScanMsg::SessionCounts(counts)).await {
                break;
            }
            if let Some(u) = usage_opt {
                if !publish(&usage_tx, ScanMsg::Usage(u)).await {
                    break;
                }
            }
        }
    });
}

/// Price the week. A run that fails with nothing stored for this week leaves
/// the bar out; the reason is in the log and in `hal spend`.
pub(crate) fn spawn_spend(spend_tx: mpsc::Sender<ScanMsg>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(config::get().spend.refresh_interval());
        loop {
            interval.tick().await;
            match tokio::task::spawn_blocking(spend::read).await {
                Ok(Ok(spend)) => {
                    let _ = spend_tx.send(ScanMsg::Spend(spend)).await;
                }
                Ok(Err(error)) => log::warn!("spend: {error}"),
                Err(_) => {}
            }
        }
    });
}

/// Persistent agents. The supervisor loops live in one hal process (one
/// tokio task per agent dir; see [`harness::duty::Duty`]); the TUI reads their state back from disk on
/// a short timer and right after every tick report, so CLI-side changes
/// (poke, pause, notes) show up too. Returns whether the supervisor runs.
pub(crate) fn spawn_harness(harness_tx: mpsc::Sender<ScanMsg>) -> bool {
    let (tick_tx, mut tick_rx) = mpsc::channel::<harness::supervisor::TickReport>(16);
    let supervisor_on = config::get().harness.enabled;
    if supervisor_on {
        let _manager = harness::supervisor::spawn(tick_tx);
    }
    tokio::spawn(async move {
        let mut refresh = tokio::time::interval(config::get().harness.refresh());
        refresh.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = refresh.tick() => {}
                report = tick_rx.recv() => {
                    match report {
                        Some(r) => {
                            if !publish(&harness_tx, ScanMsg::HarnessTick(r)).await {
                                break;
                            }
                        }
                        None => {
                            // Supervisor off: keep refreshing for CLI-driven agents.
                            refresh.tick().await;
                        }
                    }
                }
            }
            if !harness::root_exists() {
                continue;
            }
            let agents = tokio::task::spawn_blocking(harness::scan)
                .await
                .unwrap_or_default();
            if !publish(&harness_tx, ScanMsg::Harness(agents)).await {
                break;
            }
        }
    });
    supervisor_on
}

/// The Inbox: ask every source on `[inbox].poll_secs`, the first time at
/// once. Sources answer in parallel, each as soon as it has.
pub(crate) fn spawn_inbox(tx: mpsc::Sender<ScanMsg>) {
    let sources = Source::all();
    if sources.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(config::get().inbox.poll());
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            if tx.is_closed() {
                break;
            }
            for source in &sources {
                tokio::spawn(ask_inbox_source(tx.clone(), source.clone()));
            }
        }
    });
}

/// Ask one source for its listing and publish the answer.
pub(crate) async fn ask_inbox_source(tx: mpsc::Sender<ScanMsg>, source: Source) {
    let name = source.name.clone();
    let answer = tokio::task::spawn_blocking(move || source.list())
        .await
        .unwrap_or_else(|e| Err(format!("{name}: {e}")));
    let _ = publish(
        &tx,
        ScanMsg::Inbox {
            source: name,
            answer,
        },
    )
    .await;
}

/// Do `act` to `key` through its source, then ask the source again: the
/// item it acted on moves on.
pub(crate) fn spawn_inbox_act(tx: mpsc::Sender<ScanMsg>, source: String, key: String, act: Act) {
    let Some(source) = Source::all().into_iter().find(|s| s.name == source) else {
        return;
    };
    tokio::spawn(async move {
        let actor = source.clone();
        let said = tokio::task::spawn_blocking(move || actor.act(&key, act))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        if !publish(&tx, ScanMsg::InboxActed(said)).await {
            return;
        }
        ask_inbox_source(tx, source).await;
    });
}

/// Ask `key`'s source to explain it, and publish what it said.
pub(crate) fn spawn_inbox_explain(tx: mpsc::Sender<ScanMsg>, source: String, key: String) {
    let Some(source) = Source::all().into_iter().find(|s| s.name == source) else {
        return;
    };
    tokio::spawn(async move {
        let asked = key.clone();
        let answer = tokio::task::spawn_blocking(move || source.explain(&asked))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        let _ = publish(&tx, ScanMsg::InboxExplained { key, answer }).await;
    });
}

/// The session grid's scanner, and the detail loader that reads from its
/// latest scan.
///
/// Fallback timer catches PID deaths (not a filesystem event) and events
/// missed when a watched dir is rotated or recreated. Its initial tick
/// fires immediately, serving as the startup scan.
pub(crate) fn spawn_session_scanner(
    session_scan_tx: mpsc::Sender<ScanMsg>,
    mut detail_rx: mpsc::Receiver<String>,
) {
    let (session_invalidate_tx, mut session_invalidate_rx) = mpsc::channel::<()>(1);
    watcher::spawn_fs_watcher(session_invalidate_tx);

    tokio::spawn(async move {
        let mut fallback = tokio::time::interval(config::get().scan.fs_fallback_interval());
        fallback.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut full_reconcile = tokio::time::interval(Duration::from_secs(10));
        full_reconcile.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Consume the full interval's immediate tick: the startup scan below
        // stands in for it, then full missed-event recovery runs every 10s.
        full_reconcile.tick().await;
        let mut latest_sessions: Vec<models::SessionInfo> = Vec::new();
        if !roster_scan(&session_scan_tx, &mut latest_sessions).await {
            return;
        }

        loop {
            tokio::select! {
                _ = fallback.tick() => {
                    let open = if latest_sessions.is_empty() {
                        full_scan(&session_scan_tx, &mut latest_sessions).await
                    } else if scanner::refresh_process_liveness(&mut latest_sessions) {
                        let list = ScanMsg::SessionList(latest_sessions.clone());
                        publish(&session_scan_tx, list).await
                    } else {
                        true
                    };
                    if !open {
                        break;
                    }
                }
                _ = full_reconcile.tick() => {
                    if !roster_scan(&session_scan_tx, &mut latest_sessions).await {
                        break;
                    }
                }
                Some(()) = session_invalidate_rx.recv() => {
                    if !full_scan(&session_scan_tx, &mut latest_sessions).await {
                        break;
                    }
                }
                Some(session_id) = detail_rx.recv() => {
                    let sessions = latest_sessions.clone();
                    let detail = tokio::task::spawn_blocking(move || {
                        scanner::load_detail(&session_id, &sessions)
                    })
                    .await
                    .ok()
                    .flatten();
                    if let Some(d) = detail {
                        if !publish(&session_scan_tx, ScanMsg::Detail(d)).await {
                            break;
                        }
                    }
                }
            }
        }
    });
}

/// Rescan every session, keep the result as the scanner's latest snapshot,
/// and publish it. False once the event loop is gone (see [`publish`]).
async fn full_scan(tx: &mpsc::Sender<ScanMsg>, latest: &mut Vec<models::SessionInfo>) -> bool {
    let sessions = tokio::task::spawn_blocking(scanner::scan_sessions)
        .await
        .unwrap_or_default();
    *latest = sessions.clone();
    publish(tx, ScanMsg::SessionList(sessions)).await
}

/// [`full_scan`] that also keeps the roster: it takes in the hosted sessions
/// the scan saw, and starts again every session lost with its tmux server
/// (see [`roster::round`]). Runs at startup and on the 10 s reconcile, not on
/// every file event: a round asks tmux twice and locks `~/.hal/roster.json`.
async fn roster_scan(tx: &mpsc::Sender<ScanMsg>, latest: &mut Vec<models::SessionInfo>) -> bool {
    let (sessions, report) = tokio::task::spawn_blocking(|| {
        let before = roster::Census::take().ok().flatten().map(|c| c.server);
        let sessions = scanner::scan_sessions();
        let report = match roster::round(before, &sessions, &SystemAgentRuntime) {
            Ok(revivals) => roster::report(&revivals),
            Err(e) => {
                log::warn!("roster: {e}");
                None
            }
        };
        (sessions, report)
    })
    .await
    .unwrap_or_default();
    *latest = sessions.clone();
    if let Some(line) = report {
        if !publish(tx, ScanMsg::Status(line)).await {
            return false;
        }
    }
    publish(tx, ScanMsg::SessionList(sessions)).await
}

/// Refresh per-task usage stats every 30s.
pub(crate) fn spawn_task_stats(task_stats_tx: mpsc::Sender<ScanMsg>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            if let Ok(stats) = tokio::task::spawn_blocking(hal_lib::tasks::stats::refresh).await {
                if !publish(&task_stats_tx, ScanMsg::TaskStats(stats)).await {
                    break;
                }
            }
        }
    });
}

/// Run one metrics scan, streaming progress as it goes.
pub(crate) fn spawn_metrics(tx: mpsc::Sender<ScanMsg>) {
    tokio::spawn(async move {
        let progress_tx = tx.clone();
        let fut = tokio::task::spawn_blocking(move || {
            // Throttle progress updates: the scanner rips through
            // several hundred files per second on warm cache, so report
            // at most every ~20 files (plus the 0 and N boundaries) to
            // keep the 16-slot channel from ever filling.
            let mut last_sent: usize = 0;
            metrics::analyze_with_progress(|scanned, total| {
                let at_edge = scanned == 0 || scanned == total;
                if at_edge || scanned.saturating_sub(last_sent) >= 20 {
                    last_sent = scanned;
                    let _ = progress_tx.try_send(ScanMsg::MetricsProgress { scanned, total });
                }
            })
        });
        if let Ok(m) = fut.await {
            let _ = tx.send(ScanMsg::Metrics(m)).await;
        }
    });
}

/// Deliver `prompt` (see [`send::Delivery`]) off the event-loop thread and
/// report the outcome over `tx` as a [`ScanMsg::DispatchResult`]. `send_prompt` forks+execs tmux
/// twice and sleeps ~80ms, which would freeze render and input for
/// 100-160ms. The status line is `ok_msg` on success and
/// `"<err_prefix>: <error>"` on failure, which is also logged.
pub(crate) fn spawn_dispatch(
    tx: mpsc::Sender<ScanMsg>,
    tmux: String,
    prompt: String,
    delivery: send::Delivery,
    ok_msg: String,
    err_prefix: String,
) {
    tokio::spawn(async move {
        let ok = tokio::task::spawn_blocking(move || delivery.deliver(&tmux, &prompt))
            .await
            .unwrap_or_else(|e| Err(io::Error::other(format!("dispatch task panicked: {}", e))))
            .map(|()| ok_msg)
            .map_err(|e| {
                log::warn!("dispatch: send_prompt failed: {}", e);
                format!("{}: {}", err_prefix, e)
            });
        let _ = tx.send(ScanMsg::DispatchResult { ok }).await;
    });
}
