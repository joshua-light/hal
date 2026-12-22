//! Session discovery: find every agent session on disk and report its state.
//! Read-only: nothing here writes to an agent's transcript or status files.
//!
//! - [`scanner`] — the live-grid scan; merges Claude, Pi, Codex and hal-code
//!   sessions and terminals.
//! - `claude` — Claude session discovery.
//! - [`pi`] — Pi session discovery.
//! - [`codex`] — Codex session discovery.
//! - [`hal_code`] — `hal-code` CLI session discovery.
//! - [`terminal`] — the shells `t` opens, found by their tmux session name.
//! - `common` — helpers shared by the scanners.
//! - [`pi_bridge`] — Pi extension heartbeat files.
//! - [`dir_cache`] — per-directory listing cache for the orphan/inactive walks.
//! - [`index`] — the session archive: every transcript on disk, however old.
//! - [`count`] — sessions created today and this week.
//! - [`screen`] — the dialog open on a session's screen.
//! - [`news`] — which waiting sessions a reader was already told about.
//! - [`listing`] — a session as `hal --no-tui` prints it, as text or JSON.
//! - [`watcher`] — filesystem watcher that signals a rescan.

mod claude;
pub mod codex;
mod common;
pub mod count;
pub mod dir_cache;
pub mod hal_code;
// Preserve the public module path for existing hal-lib users.
pub use hal_code as harness;
pub mod index;
pub mod listing;
pub mod news;
pub mod pi;
pub mod pi_bridge;
pub mod scanner;
pub mod screen;
pub mod terminal;
pub mod watcher;
