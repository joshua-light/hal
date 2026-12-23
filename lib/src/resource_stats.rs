//! How the broker's resources have been used: the Resources tab's data.
//!
//! The broker writes one `ledger.jsonl` line per hold or queued claim that
//! ended, and `holdings.json` with the ones still open. This module reads
//! both, with the registry's resources and accounts, and turns them into a
//! [`Report`] per time [`Window`]: how busy each resource was, who held it,
//! how long others waited, and what a skill could do better.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

/// A hold gap the broker counts as idle; mirrors `IDLE_GAP` in the broker.
const IDLE_GAP: f64 = 120.0;

/// One resource from `[resources.<name>]`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resource {
    pub name: String,
    pub host: String,
    /// The host's `ssh` name; `None` for this machine.
    pub ssh: Option<String>,
    pub description: Option<String>,
    /// The heading it stands under in the tab: `Checkouts`, `Devices`.
    pub group: Option<String>,
}

/// Who held or waited, as the ledger names them.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Holder {
    /// A worker's task id, or a guest's own name.
    pub holder: String,
    /// `worker` or `guest`.
    #[serde(default)]
    pub who: String,
    pub kind: Option<String>,
    pub role: Option<String>,
    pub skill: Option<String>,
}

impl Holder {
    /// What a hold is credited to: the skill that claimed it, else the
    /// worker's task kind and role, else the guest's name. Grouping by this
    /// is what points at the skill to rewrite.
    pub fn label(&self) -> String {
        if let Some(skill) = self.skill.as_deref().filter(|s| !s.is_empty()) {
            return skill.to_string();
        }
        match (self.kind.as_deref(), self.role.as_deref()) {
            (Some(kind), Some(role)) => format!("{kind}/{role}"),
            _ => self.holder.clone(),
        }
    }
}

/// How a hold ended.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Ended {
    /// The session handed it back.
    Release,
    /// The session ended still holding it.
    Exit,
    /// A queued claim taken back before it was granted.
    Withdrawn,
}

/// One hold, ended or open. Times are Unix seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Hold {
    pub resource: String,
    pub by: Holder,
    pub start: f64,
    /// `None` while the hold is open.
    pub end: Option<f64>,
    /// Seconds queued before the grant.
    pub waited: f64,
    pub ended: Option<Ended>,
    /// Seconds with no tool running; `None` when it cannot be told.
    pub idle: Option<f64>,
}

/// A claim that waited, granted or not. Times are Unix seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Wait {
    pub resource: String,
    pub by: Holder,
    pub start: f64,
    pub end: Option<f64>,
}

/// An account's quota, from the broker's `usage.json`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Account {
    pub name: String,
    pub provider: String,
    /// `ready`, `login_required`, `throttled`, `unknown` or `disabled`.
    pub health: String,
    /// `(window name, percent used)`.
    pub windows: Vec<(String, f64)>,
}

/// Everything the broker has on disk.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// By group, then by name; the ones without a group last.
    pub resources: Vec<Resource>,
    pub holds: Vec<Hold>,
    pub waits: Vec<Wait>,
    pub accounts: Vec<Account>,
    /// Whether `ledger.jsonl` exists: without it, history starts now.
    pub has_ledger: bool,
}

#[derive(Deserialize)]
struct LedgerLine {
    #[serde(rename = "type")]
    kind: String,
    resource: String,
    start: f64,
    end: f64,
    #[serde(default)]
    waited: f64,
    ended: Option<Ended>,
    idle: Option<f64>,
    #[serde(flatten)]
    by: Holder,
}

#[derive(Deserialize)]
struct OpenHold {
    start: f64,
    #[serde(default)]
    waited: f64,
    activity: Option<Activity>,
    #[serde(flatten)]
    by: Holder,
}

#[derive(Deserialize)]
struct Activity {
    last: f64,
    idle: f64,
    in_tool: bool,
    ends_seen: bool,
}

#[derive(Deserialize)]
struct OpenWait {
    resource: String,
    start: f64,
    #[serde(flatten)]
    by: Holder,
}

#[derive(Default, Deserialize)]
struct Holdings {
    #[serde(default)]
    holds: BTreeMap<String, OpenHold>,
    #[serde(default)]
    waits: BTreeMap<String, OpenWait>,
}

#[derive(Default, Deserialize)]
struct Registry {
    #[serde(default)]
    hosts: BTreeMap<String, HostEntry>,
    #[serde(default)]
    resources: BTreeMap<String, ResourceEntry>,
    #[serde(default)]
    accounts: BTreeMap<String, AccountEntry>,
}

#[derive(Default, Deserialize)]
struct HostEntry {
    ssh: Option<String>,
}

#[derive(Deserialize)]
struct ResourceEntry {
    host: String,
    description: Option<String>,
    group: Option<String>,
}

#[derive(Deserialize)]
struct AccountEntry {
    provider: String,
}

#[derive(Default, Deserialize)]
struct UsageEntry {
    #[serde(default)]
    health: String,
    #[serde(default)]
    windows: Vec<UsageWindow>,
}

#[derive(Deserialize)]
struct UsageWindow {
    name: String,
    used: f64,
}

/// Read the registry and the broker's files. Missing or broken files read
/// as empty: a hub without a broker shows an empty tab, not an error.
pub fn load(now: f64) -> Snapshot {
    match (
        crate::resources::config_path(),
        crate::resources::state_dir(),
    ) {
        (Some(config), Some(dir)) => load_from(&config, &dir, now),
        _ => Snapshot::default(),
    }
}

/// The ledger's path, for the empty-state hint.
pub fn ledger_path() -> Option<std::path::PathBuf> {
    crate::resources::state_dir().map(|d| d.join("ledger.jsonl"))
}

fn assemble(
    registry: Registry,
    ledger: &str,
    holdings: Holdings,
    usage: BTreeMap<String, UsageEntry>,
    now: f64,
) -> Snapshot {
    let mut resources: Vec<Resource> = registry
        .resources
        .into_iter()
        .map(|(name, r)| Resource {
            ssh: registry.hosts.get(&r.host).and_then(|h| h.ssh.clone()),
            name,
            host: r.host,
            description: r.description,
            group: r.group.filter(|g| !g.trim().is_empty()),
        })
        .collect();
    // The registry reads by name, and a stable sort keeps that inside a group.
    resources.sort_by_key(|r| (r.group.is_none(), r.group.clone()));
    let mut holds = Vec::new();
    let mut waits = Vec::new();
    // A broken line is one lost hold, not a lost history.
    for line in ledger
        .lines()
        .filter_map(|l| serde_json::from_str::<LedgerLine>(l).ok())
    {
        if line.kind == "hold" {
            if line.waited > 0.0 {
                waits.push(Wait {
                    resource: line.resource.clone(),
                    by: line.by.clone(),
                    start: line.start - line.waited,
                    end: Some(line.start),
                });
            }
            holds.push(Hold {
                resource: line.resource,
                by: line.by,
                start: line.start,
                end: Some(line.end),
                waited: line.waited,
                ended: line.ended,
                idle: line.idle,
            });
        } else if line.kind == "wait" {
            waits.push(Wait {
                resource: line.resource,
                by: line.by,
                start: line.start,
                end: Some(line.end),
            });
        }
    }
    for (resource, open) in holdings.holds {
        if open.waited > 0.0 {
            waits.push(Wait {
                resource: resource.clone(),
                by: open.by.clone(),
                start: open.start - open.waited,
                end: Some(open.start),
            });
        }
        holds.push(Hold {
            idle: open.activity.as_ref().and_then(|a| open_idle(a, now)),
            resource,
            by: open.by,
            start: open.start,
            end: None,
            waited: open.waited,
            ended: None,
        });
    }
    for open in holdings.waits.into_values() {
        waits.push(Wait {
            resource: open.resource,
            by: open.by,
            start: open.start,
            end: None,
        });
    }
    let accounts = registry
        .accounts
        .into_iter()
        .map(|(name, a)| {
            let entry = usage.get(&name);
            Account {
                health: entry
                    .map(|u| u.health.clone())
                    .filter(|h| !h.is_empty())
                    .unwrap_or_else(|| "unknown".into()),
                windows: entry
                    .map(|u| u.windows.iter().map(|w| (w.name.clone(), w.used)).collect())
                    .unwrap_or_default(),
                name,
                provider: a.provider,
            }
        })
        .collect();
    Snapshot {
        resources,
        holds,
        waits,
        accounts,
        has_ledger: false,
    }
}

/// Idle time of an open hold so far, as the broker would count it if the
/// hold ended `now`.
fn open_idle(a: &Activity, now: f64) -> Option<f64> {
    if !a.ends_seen {
        return None;
    }
    let tail = if a.in_tool { 0.0 } else { now - a.last };
    Some(a.idle + if tail > IDLE_GAP { tail } else { 0.0 })
}

/// The span the tab reports on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Window {
    #[default]
    Day,
    Week,
    Month,
}

impl Window {
    pub const ALL: [Window; 3] = [Window::Day, Window::Week, Window::Month];

    pub fn label(self) -> &'static str {
        match self {
            Window::Day => "24h",
            Window::Week => "7d",
            Window::Month => "30d",
        }
    }

    pub fn seconds(self) -> f64 {
        const DAY: f64 = 86_400.0;
        match self {
            Window::Day => DAY,
            Window::Week => 7.0 * DAY,
            Window::Month => 30.0 * DAY,
        }
    }

    /// How many slices the busy chart has: an hour, six hours, a day.
    pub fn buckets(self) -> usize {
        match self {
            Window::Day => 24,
            Window::Week => 28,
            Window::Month => 30,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Window::Day => Window::Week,
            Window::Week => Window::Month,
            Window::Month => Window::Day,
        }
    }
}

/// Where a resource stands right now.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Free,
    /// Held by `by` since `since`, with `queue` sessions waiting.
    Held {
        by: Holder,
        since: f64,
        idle: Option<f64>,
        queue: Vec<String>,
    },
}

/// One holder's share of a resource in the window.
#[derive(Clone, Debug, PartialEq)]
pub struct Share {
    pub label: String,
    /// Seconds held inside the window.
    pub held: f64,
    pub holds: usize,
    /// Idle seconds, over the holds whose idle time is known.
    pub idle: f64,
    /// Held seconds of the holds whose idle time is known.
    pub timed: f64,
    /// Holds that ended with the session rather than a release.
    pub exits: usize,
}

/// What a skill author can act on.
#[derive(Clone, Debug, PartialEq)]
pub enum Insight {
    /// `holder` sat idle on the resource for `share` of its held time.
    Idle { holder: String, share: f64 },
    /// `exits` of `holds` holds by `holder` were never released.
    NoRelease {
        holder: String,
        exits: usize,
        holds: usize,
    },
    /// Claims waited `p95` seconds; `holder` holds it longest.
    Contended {
        p95: f64,
        holder: String,
        median_hold: f64,
    },
    /// Busy for `share` of the window.
    Saturated { share: f64 },
    /// No one held it in the window.
    Unused,
}

/// One resource over a [`Window`].
#[derive(Clone, Debug, PartialEq)]
pub struct ResourceReport {
    pub resource: Resource,
    pub state: State,
    /// Share of the window it was held, 0..=1.
    pub busy: f64,
    /// Busy share per slice of the window, oldest first.
    pub buckets: Vec<f64>,
    /// Holds that overlap the window.
    pub holds: usize,
    pub median_hold: Option<f64>,
    /// Claims that queued in the window, granted or not.
    pub waits: usize,
    pub p95_wait: Option<f64>,
    /// Idle share of the held time whose idle time is known.
    pub idle_share: Option<f64>,
    pub exits: usize,
    /// Holders, most held first.
    pub shares: Vec<Share>,
    pub insights: Vec<Insight>,
}

impl ResourceReport {
    /// How many of the insights ask for a change. Being unused is worth
    /// saying, but there is nothing to fix in it.
    pub fn fixes(&self) -> usize {
        self.insights
            .iter()
            .filter(|i| !matches!(i, Insight::Unused))
            .count()
    }
}

/// The whole tab over one window.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub window: Window,
    pub resources: Vec<ResourceReport>,
    /// Whether any hold in the window named its skill.
    pub skills_named: bool,
}

/// Seconds of `[start, end)` inside `[from, to)`.
fn overlap(start: f64, end: f64, from: f64, to: f64) -> f64 {
    (end.min(to) - start.max(from)).max(0.0)
}

/// The value at quantile `q` of `values`, nearest rank.
fn quantile(mut values: Vec<f64>, q: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let rank = ((q * values.len() as f64).ceil() as usize).clamp(1, values.len());
    Some(values[rank - 1])
}

pub fn report(snapshot: &Snapshot, window: Window, now: f64) -> Report {
    let from = now - window.seconds();
    let resources = snapshot
        .resources
        .iter()
        .map(|r| resource_report(snapshot, r, window, from, now))
        .collect();
    let skills_named = snapshot
        .holds
        .iter()
        .any(|h| h.end.unwrap_or(now) > from && h.by.skill.is_some());
    Report {
        window,
        resources,
        skills_named,
    }
}

fn resource_report(
    snapshot: &Snapshot,
    resource: &Resource,
    window: Window,
    from: f64,
    now: f64,
) -> ResourceReport {
    let holds: Vec<&Hold> = snapshot
        .holds
        .iter()
        .filter(|h| h.resource == resource.name && h.end.unwrap_or(now) > from)
        .collect();
    let waits: Vec<&Wait> = snapshot
        .waits
        .iter()
        .filter(|w| w.resource == resource.name && w.end.unwrap_or(now) > from)
        .collect();

    let span = |h: &Hold| overlap(h.start, h.end.unwrap_or(now), from, now);
    let busy = (holds.iter().map(|h| span(h)).sum::<f64>() / window.seconds()).min(1.0);
    let slice = window.seconds() / window.buckets() as f64;
    let buckets = (0..window.buckets())
        .map(|i| {
            let (a, b) = (from + i as f64 * slice, from + (i + 1) as f64 * slice);
            let held: f64 = holds
                .iter()
                .map(|h| overlap(h.start, h.end.unwrap_or(now), a, b))
                .sum();
            (held / slice).min(1.0)
        })
        .collect();

    let mut by_label: BTreeMap<String, Share> = BTreeMap::new();
    for h in &holds {
        let label = h.by.label();
        let share = by_label.entry(label.clone()).or_insert(Share {
            label,
            held: 0.0,
            holds: 0,
            idle: 0.0,
            timed: 0.0,
            exits: 0,
        });
        let held = span(h);
        share.held += held;
        share.holds += 1;
        if let Some(idle) = h.idle {
            // Idle time is per hold; scale it to the part inside the window.
            let whole = h.end.unwrap_or(now) - h.start;
            let inside = if whole > 0.0 { held / whole } else { 1.0 };
            share.idle += idle.min(whole) * inside;
            share.timed += held;
        }
        if h.ended == Some(Ended::Exit) {
            share.exits += 1;
        }
    }
    let mut shares: Vec<Share> = by_label.into_values().collect();
    shares.sort_by(|a, b| b.held.total_cmp(&a.held));

    let timed: f64 = shares.iter().map(|s| s.timed).sum();
    let idle_share = (timed > 0.0).then(|| shares.iter().map(|s| s.idle).sum::<f64>() / timed);
    let exits = shares.iter().map(|s| s.exits).sum();
    let median_hold = quantile(
        holds
            .iter()
            .map(|h| h.end.unwrap_or(now) - h.start)
            .collect(),
        0.5,
    );
    let p95_wait = quantile(
        waits
            .iter()
            .map(|w| w.end.unwrap_or(now) - w.start)
            .collect(),
        0.95,
    );

    let open = holds.iter().find(|h| h.end.is_none());
    let state = match open {
        Some(h) => State::Held {
            by: h.by.clone(),
            since: h.start,
            idle: h.idle,
            queue: waits
                .iter()
                .filter(|w| w.end.is_none())
                .map(|w| w.by.label())
                .collect(),
        },
        None => State::Free,
    };

    let mut report = ResourceReport {
        resource: resource.clone(),
        state,
        busy,
        buckets,
        holds: holds.len(),
        median_hold,
        waits: waits.len(),
        p95_wait,
        idle_share,
        exits,
        shares,
        insights: Vec::new(),
    };
    report.insights = insights(&report);
    report
}

/// The rules behind the tab's advice. Thresholds favour few, loud findings:
/// a skill rewrite is worth it only when the waste is large.
fn insights(r: &ResourceReport) -> Vec<Insight> {
    let mut out = Vec::new();
    if r.holds == 0 {
        out.push(Insight::Unused);
        return out;
    }
    for s in &r.shares {
        if s.timed >= 600.0 && s.idle / s.timed >= 0.3 {
            out.push(Insight::Idle {
                holder: s.label.clone(),
                share: s.idle / s.timed,
            });
        }
    }
    for s in &r.shares {
        // One stray exit is a crash, not a habit: wait for a pattern.
        if s.exits >= 2 && s.holds >= 3 && s.exits * 4 >= s.holds {
            out.push(Insight::NoRelease {
                holder: s.label.clone(),
                exits: s.exits,
                holds: s.holds,
            });
        }
    }
    if let (Some(p95), Some(top), Some(median)) = (r.p95_wait, r.shares.first(), r.median_hold) {
        if p95 >= 300.0 {
            out.push(Insight::Contended {
                p95,
                holder: top.label.clone(),
                median_hold: median,
            });
        }
    }
    if r.busy >= 0.8 {
        out.push(Insight::Saturated { share: r.busy });
    }
    out
}

/// `90s`, `14m`, `3h 20m`, `2d 4h`.
pub fn duration(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m", s / 60),
        3600..86_400 if s % 3600 / 60 == 0 => format!("{}h", s / 3600),
        3600..86_400 => format!("{}h {}m", s / 3600, s % 3600 / 60),
        _ => format!("{}d {}h", s / 86_400, s % 86_400 / 3600),
    }
}

/// [`load`] from an explicit registry and state directory.
pub fn load_from(config: &Path, dir: &Path, now: f64) -> Snapshot {
    let registry: Registry = std::fs::read_to_string(config)
        .ok()
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or_default();
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
    let ledger = read("ledger.jsonl");
    let mut snapshot = assemble(
        registry,
        ledger.as_deref().unwrap_or(""),
        read("holdings.json")
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default(),
        read("usage.json")
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default(),
        now,
    );
    snapshot.has_ledger = ledger.is_some();
    snapshot
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_000_000.0;
    const HOUR: f64 = 3600.0;

    fn fixture() -> (tempfile::TempDir, Snapshot) {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("resources.toml");
        std::fs::write(
            &config,
            r#"
[hosts.main]
[hosts.wh]
ssh = "workhorse"
[resources.android]
host = "wh"
description = "Android phone"
[resources.main-tps]
host = "main"
[accounts.cc-1]
provider = "claude"
home_mode = "default"
"#,
        )
        .unwrap();
        let line = |v: serde_json::Value| v.to_string() + "\n";
        let ledger = [
            // tps/verification: two hours, one of them idle, never released.
            line(
                serde_json::json!({"type": "hold", "resource": "android", "holder": "tk-1",
                "who": "worker", "kind": "tps", "role": "verification", "skill": null,
                "start": NOW - 5.0 * HOUR, "end": NOW - 3.0 * HOUR, "waited": 0,
                "ended": "exit", "idle": HOUR, "tools": 40}),
            ),
            // A guest, waited ten minutes.
            line(
                serde_json::json!({"type": "hold", "resource": "android", "holder": "by hand",
                "who": "guest", "kind": null, "role": null, "skill": "device-test",
                "start": NOW - 2.0 * HOUR, "end": NOW - 1.5 * HOUR, "waited": 600,
                "ended": "release", "idle": null, "tools": null}),
            ),
            // Outside the 24h window.
            line(
                serde_json::json!({"type": "hold", "resource": "android", "holder": "tk-0",
                "who": "worker", "kind": "tps", "role": "verification", "skill": null,
                "start": NOW - 30.0 * HOUR, "end": NOW - 29.0 * HOUR, "waited": 0,
                "ended": "release", "idle": 0, "tools": 3}),
            ),
            "not json\n".to_string(),
        ]
        .concat();
        std::fs::write(dir.path().join("ledger.jsonl"), ledger).unwrap();
        std::fs::write(
            dir.path().join("holdings.json"),
            serde_json::json!({"holds": {"android": {"session": "w2", "holder": "tk-2", "who": "worker",
                "kind": "tps", "role": "implementation", "skill": null, "start": NOW - 0.5 * HOUR,
                "waited": 0, "activity": {"last": NOW - 400.0, "idle": 0, "tools": 4,
                "in_tool": false, "ends_seen": true}}},
                "waits": {"w3 android": {"session": "w3", "holder": "tk-3", "who": "worker",
                "kind": "tps", "role": "verification", "skill": null, "resource": "android",
                "start": NOW - 60.0}}})
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("usage.json"),
            r#"{"cc-1": {"health": "ready", "windows": [{"name": "five_hour", "used": 42.0}]}}"#,
        )
        .unwrap();
        let snapshot = load_from(&config, dir.path(), NOW);
        (dir, snapshot)
    }

    #[test]
    fn busy_counts_only_the_window() {
        let (_dir, snapshot) = fixture();
        let day = report(&snapshot, Window::Day, NOW);
        let android = &day.resources[0];
        assert_eq!(android.resource.name, "android");
        assert_eq!(android.resource.ssh.as_deref(), Some("workhorse"));
        // 2h + 0.5h + 0.5h open, of 24h.
        assert!((android.busy - 3.0 / 24.0).abs() < 1e-9);
        assert_eq!(android.holds, 3);
        assert_eq!(android.buckets.len(), 24);
        assert!((android.buckets[23] - 0.5).abs() < 1e-9);
        assert_eq!(day.resources[1].insights, vec![Insight::Unused]);
        let week = report(&snapshot, Window::Week, NOW);
        assert_eq!(week.resources[0].holds, 4);
    }

    #[test]
    fn resources_stand_by_group_and_the_ungrouped_come_last() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("resources.toml");
        std::fs::write(
            &config,
            r#"
[hosts.main]
[resources.android]
host = "main"
group = "Devices"
[resources.lock]
host = "main"
[resources.main-tps]
host = "main"
group = "Checkouts"
[resources.wh-tps]
host = "main"
group = "Checkouts"
"#,
        )
        .unwrap();
        let snapshot = load_from(&config, dir.path(), NOW);
        let names: Vec<_> = snapshot.resources.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["main-tps", "wh-tps", "android", "lock"]);
    }

    #[test]
    fn the_open_hold_and_its_queue_are_the_state() {
        let (_dir, snapshot) = fixture();
        let android = &report(&snapshot, Window::Day, NOW).resources[0];
        match &android.state {
            State::Held {
                by, idle, queue, ..
            } => {
                assert_eq!(by.holder, "tk-2");
                assert_eq!(*idle, Some(400.0));
                assert_eq!(queue, &vec!["tps/verification".to_string()]);
            }
            other => panic!("expected held, got {other:?}"),
        }
    }

    #[test]
    fn holds_are_credited_to_the_skill_else_the_role() {
        let (_dir, snapshot) = fixture();
        let day = report(&snapshot, Window::Day, NOW);
        let labels: Vec<_> = day.resources[0]
            .shares
            .iter()
            .map(|s| s.label.as_str())
            .collect();
        assert_eq!(
            labels,
            ["tps/verification", "device-test", "tps/implementation"]
        );
        assert!(day.skills_named);
    }

    #[test]
    fn idle_and_unreleased_holds_become_advice() {
        let (_dir, snapshot) = fixture();
        let android = &report(&snapshot, Window::Day, NOW).resources[0];
        assert!(android.insights.contains(&Insight::Idle {
            holder: "tps/verification".into(),
            share: 0.5
        }));
        // One exit in one hold is too few to call a habit; the render
        // test's fixture covers the repeated case.
        assert!(!android
            .insights
            .iter()
            .any(|i| matches!(i, Insight::NoRelease { .. })));
        // Waits: 600s granted, 60s still queued.
        assert_eq!(android.waits, 2);
        assert_eq!(android.p95_wait, Some(600.0));
        assert!(android.insights.contains(&Insight::Contended {
            p95: 600.0,
            holder: "tps/verification".into(),
            median_hold: 1800.0
        }));
    }

    #[test]
    fn accounts_carry_their_quota() {
        let (_dir, snapshot) = fixture();
        assert_eq!(
            snapshot.accounts,
            vec![Account {
                name: "cc-1".into(),
                provider: "claude".into(),
                health: "ready".into(),
                windows: vec![("five_hour".into(), 42.0)],
            }]
        );
        assert!(snapshot.has_ledger);
    }

    #[test]
    fn durations_read_short() {
        assert_eq!(duration(42.0), "42s");
        assert_eq!(duration(14.0 * 60.0), "14m");
        assert_eq!(duration(2.0 * HOUR), "2h");
        assert_eq!(duration(3.0 * HOUR + 1200.0), "3h 20m");
        assert_eq!(duration(52.0 * HOUR), "2d 4h");
    }
}
