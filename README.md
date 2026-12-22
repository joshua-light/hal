# hal

An AI-first personal task board in the terminal. hal hands your tasks to
coding agents, and finds every Claude Code, Pi, Codex and hal-code session on your
machine to show them in one grid, with each session's state, running tool,
context use and a live transcript tail.

![The Sessions tab: sessions grouped by folder, the selected one's pane live beside them](docs/screenshots/sessions.png)

hal used to be called cc-hub. Its first run moves `~/.cc-hub` to `~/.hal`
and the cache directory from `cc-hub` to `hal`, leaving symlinks at the old
paths on Linux and macOS. Rename your `cc-hub-new` alias (or `$PROFILE`
function) to `hal-new` yourself: until you do, new sessions exit at once.

## Tabs

![The Tasks tab: To-Do, In Progress, Review and Done, each card showing its agent's state](docs/screenshots/tasks.png)

- **Tasks**: your cards (To-Do, In Progress, Review, Done) in a list, the
  selected one's page beside it: a name, a Markdown description and its
  attachments, edited in place. `v` switches to a kanban board. Hand a card
  to an agent, which gets the whole description; approve its plan, attach to
  its session.
- **Sessions**: every agent session in a list, the selected one's tmux pane
  live beside it. A dot shows each session's state: blinking white while it
  works, steady white when its turn is over but a command it started still
  runs, green when it is done and waits for you, blue when it asks a
  question, gray when it idles or is on hold. A desktop
  notification says when one asks while you are elsewhere. Spawn, attach,
  resume, rename, link to a task, or continue on another account.
  [More](docs/guide.md#what-a-session-is-doing).
- **[Notes](docs/guide.md#notes)**: a personal tree of Markdown pages with
  searchable icons, links and backlinks. Write in place with Vim motions or
  open a page in `$EDITOR`. Optionally [sync through a private Git repo](docs/guide.md#git-sync).
- **Agents**: persistent agents that wake on events and run unattended. Shown
  once `~/.hal/agents/` exists.
- **Inbox**: what waits on you elsewhere (review threads, questions an
  agent asked you, your pull requests that can be merged), read from sources you configure, grouped and one
  key away: a number answers an item's numbered question, `d` resolves it,
  `Space` marks it seen until it moves on, `e` explains it in plain
  words, `o` opens it.
  Shown once `[inbox.sources]` names a source: a plugin hal ships
  (`bitbucket-server`) or your own command.
- **Resources**: what the [resource broker](docs/resource-management.md)
  lends out: who holds each resource now, how busy it was over 24h, 7d or
  30d, who waited, and which skill sits on it idle or never releases it.
  Also each account's quota. Shown once `~/.hal/resources.toml` exists.
- **Metrics**: tokens, cost, interrupted tools and context growth across
  every transcript on disk.

hal also has JSON CLI verbs (`session`, `board`, `open`, `agent`, `build`,
`resource`, `usage`, `wake`) for scripts and agents: one agent can list the
other sessions, read their screens, prompt them and wait for the next one that
stops. Run `hal help`.

## Requirements

| | Linux / macOS | Windows |
|---|---|---|
| Rust | 1.88+ | 1.88+ |
| Multiplexer | [`tmux`](https://github.com/tmux/tmux) on `PATH` | [`psmux`](https://github.com/psmux/psmux), with its `tmux.exe` on `PATH` |
| Agents | any of `claude`, `pi`, `codex`, `hal-code` on `PATH` | `claude.exe` on `PATH` |
| Launch command | `hal-new` in your interactive shell | `hal-new` in PowerShell `$PROFILE` |
| Font | a Nerd Font, for the state glyphs | a Nerd Font |
| Terminal (optional) | `$TERMINAL`, else `kitty`, `foot`, `alacritty`, `wezterm` or `ghostty`, to reattach a detached session in a new window | not used |
| Window control (optional) | Hyprland, X11 with `xdotool`, or macOS with Accessibility permission | not supported |
| Resource broker (optional) | Python 3.11+, for `hal resource` | not supported: named accounts need Unix |

hal runs every session it spawns in a detached multiplexer session. That
lets it type prompts into an agent without stealing focus, and keeps the agent
alive when you close its terminal.

hal starts Claude with one shell command, `hal-new`. The name differs
from `hal` so the alias cannot shadow the binary. Define it with the flags
you want:

```sh
# ~/.bashrc or ~/.zshrc
alias hal-new='claude --dangerously-skip-permissions'
```

```powershell
# $PROFILE
function hal-new { claude --dangerously-skip-permissions @args }
```

## Build and run

```sh
cargo build --release
target/release/hal            # the TUI
target/release/hal --no-tui   # print discovered sessions and exit (--json: one object each)
```

Logs go to `$XDG_CACHE_HOME/hal/` (Linux), `~/Library/Caches/hal/`
(macOS) or `%LOCALAPPDATA%\hal\` (Windows). hal prints the path on exit.

## Multiple Claude accounts

`--claude-config-dir <path>` is shorthand for Claude Code's
`CLAUDE_CONFIG_DIR`. hal reads that account's sessions, usage and metrics,
and every `claude` it launches runs under that account. Run one hal per
account:

```sh
hal                                         # default ~/.claude
hal --claude-config-dir ~/.claude-personal  # second terminal
```

Both instances share one usage store, `~/.hal/usage.json`, keyed by
account.

To route task sessions across several accounts automatically, and move them
when an account runs out, set up the resource broker
([resource-management.md](docs/resource-management.md)).

## Platform notes

- **Windows** has no window focus; psmux ignores the
  `list-clients -F` format hal would need. Use the embedded pane (`Enter` on a
  session or terminal) instead of an external window. psmux also takes
  no command in `new-session`, so hal types `hal-new` into the new
  pane.
- **macOS** asks for Accessibility permission the first time hal focuses
  a window. Until you grant it, focus fails with a "no window" status.
- **`hal-new` must resolve in an interactive shell.** hal runs
  `$SHELL -ic hal-new` (Unix) or types it into PowerShell (Windows). If
  your rc file does not define it, the pane prints "command not found".
- **Cleared sessions.** Claude's `/clear` starts a new transcript under a new
  session id. hal follows the chain by matching timestamps, which is
  best-effort.

## Documentation

- [How hal works](docs/guide.md): the task board lifecycle, deep links,
  persistent agents and account moves.
- [Keybindings](docs/keybindings.md): every key, per tab and popup, in
  both schemes: IDE (the default) and Vim, and how to rebind them.
- [Configuration](docs/configuration.md): every `~/.hal/config.toml` key
  and its default.
- [CLI reference](docs/cli-reference.md): output contracts and the `agent`
  verb.
- [Resource broker](docs/resource-management.md): subscription accounts,
  task routing and shared resources.
- [Architecture](docs/architecture.md): the source layout, for contributors.

## License

MIT; see [LICENSE](LICENSE).
