# Configuration reference

hal reads `~/.hal/config.toml` once, at startup. The file is optional.
Every key has a default, so list only what you change.

The settings window (`,` on any tab) edits the key scheme, the `[ui]`
layout keys and `[theme]` in place: each change rewrites the file, keeping
its comments, and shows at once. It refuses to write while the file does not
load.

Unknown keys are rejected one at a time. hal leaves out the key at fault (a
mistyped `[ui]` key, a broken `[agents.<id>]` entry, a misspelt section) and
loads the rest of the file. It names what it left out in the status bar at
startup, on stderr after a CLI verb, and in the log. A file that cannot be
read or is not valid TOML is ignored whole, with the same notice, and the
defaults apply.

The resource broker has its own file, `~/.hal/resources.toml`; see
[resource-management.md](resource-management.md).

## `[spawn]`

| Key | Default | Meaning |
|---|---|---|
| `command` | `"hal-new"` | Command for the built-in `claude` agent. Runs through your interactive shell, so aliases and functions work. |
| `ask_name` | `true` | Ask for a name when you start a session or terminal from the TUI; Enter on the name opens it. Off, the new session opens at once. A respawn keeps its old name and never asks. |

## `[agents.<id>]`

One table per coding agent. The built-in agent `claude` always exists (kind
`claude`, `[spawn].command`); an `[agents.claude]` table replaces it. Every
account in `resources.toml` also becomes an agent under its own name, unless
a table here already uses that name.

| Key | Default | Meaning |
|---|---|---|
| `kind` | `"claude"` | Backend: `claude`, `pi`, `codex` or `hal-code`. |
| `command` | `"hal-new"` | Shell command that starts the agent. hal appends model, resume and prompt arguments, so keep `--model`/`-m`/`resume` out of it. |
| `use_bridge` | `false` | Pi only: load hal's heartbeat extension, so the hub sees the session's live state. |
| `models` | `[]` | Model-picker entries (`N`). Each is an id string or `{ label, id }`. Empty on a `claude` agent means the three built-in Claude models; on others, the command's own default. |
| `presets` | `["default", "coding"]` | Ordered preset names for hal-code in the Sessions preset picker (`P`). |
| `hotkey` | none | One character that spawns this agent in the selected session's folder on the Sessions tab. Shadows the built-in key it collides with. Malformed or duplicate hotkeys are dropped with a log warning. |
| `account` | none | A `resources.toml` account to run under. Spawning fails when the account does not exist or has another provider. |
| `effort` | none | Reasoning effort: `--effort` for Claude and hal-code, `-c model_reasoning_effort=` for Codex, ignored for Pi. |

```toml
[agents.codex]
kind = "codex"
command = "codex --yolo"
models = [{ label = "GPT 5.6 Sol", id = "gpt-5.6-sol" }]
hotkey = "C"
```

[hal-code](https://github.com/joshua-light/hal-code) supports interactive sessions, saved
transcripts and live status. The old kind `harness` and executable name still work.
A custom build should be installed as `hal-code` for process discovery.

```toml
[agents.hal-code]
kind = "hal-code"
command = "hal-code --provider codex"
hotkey = "h"
presets = ["default", "coding"]

[keymap.sessions]
handoff = "y"
```

Here `h` starts the agent directly. Press `P` to filter presets and Enter to start with
`--preset NAME`. Tab switches between configured hal-code agents. The choice applies to
this launch. Run `hal-code config` to see the available definitions before adding custom
names. To make hal-code the default for new sessions, set `default_session_agent = "hal-code"`
in `[projects]`.

## `[projects]`

| Key | Default | Meaning |
|---|---|---|
| `default_session_agent` | `"claude"` | Agent for new sessions and `hal open`. In the TUI, `A` on the Sessions tab overrides it until restart. |

## `[notes]` — optional Git sync

No repository is configured by default. Create a **private** Git repository
that you trust, give this machine read/write access, then add this to
`~/.hal/config.toml` and restart hal on each machine:

```toml
[notes]
repo = "git@github.com:YOUR-ACCOUNT/private-notes.git"
branch = "main"
sync_interval_secs = 60
```

| Key | Default | Meaning |
|---|---|---|
| `repo` | `""` | Blank disables sync. SSH, HTTPS, `file://` URL or absolute path to a Git repository. |
| `branch` | `"main"` | Branch name, without `refs/heads/`. Created on the first push if missing. |
| `sync_interval_secs` | `60` | Background polling interval while the TUI runs, clamped to 5–86400 seconds. Saves also request a sync. |

Install Git and set up SSH keys and host verification or an HTTPS credential
helper first. Test with `git ls-remote <repo>` before starting hal. Sync is
non-interactive: it cannot ask for a password or accept a new host key. Do
not put credentials in `repo`.

hal reserves **`hal-notes/`** on that branch. Leave it absent on first use
or use the folder produced by another hal client. Git history contains the
plain Markdown, titles, hierarchy, icons and Trash, including earlier versions
of deleted notes. A private repository controls access; it does not encrypt
the notebook. Recovery drafts, locks, config and other hal data aren't pushed.
See [Notes sync](guide.md#git-sync) for the merge and retry rules.

## `[tasks]`

| Key | Default | Meaning |
|---|---|---|
| `kinds` | `[]` | Words a card may carry as its kind (`T`, `board add --kind`, `&kind=`), in picker order. hal stores the word and passes it on; it never interprets it. |
| `handover_kinds` | `[]` | Kinds worked by two sessions in sequence. A `role=verification` link for any other kind is refused. Empty lets every kind hand over. |

## `[title]`

Background session titles, generated by `[spawn].command --model <model> -p`.

| Key | Default | Meaning |
|---|---|---|
| `enabled` | `true` | Generate titles. Off, cards show the first user message. |
| `model` | `"haiku"` | Model for the title call. |
| `max_length` | `40` | Maximum title length, in characters. |
| `run_timeout_secs` | `45` | Kill a title call after this long. |
| `resolve_timeout_secs` | `10` | Time limit for resolving the spawn command through the shell, paid once per process. |
| `concurrency` | `2` | Maximum title calls at once. |
| `prompt` | see below | Text placed before the session's first user message. |

The default prompt:

```text
Output a 2 or 3 word title summarizing this coding-agent user request. Output only the title — no quotes, no punctuation, no prefix like "Title:". Just the words.

Request:
```

## `[inactive]`

Sessions with no live process.

| Key | Default | Meaning |
|---|---|---|
| `window_secs` | `259200` (3 days) | Show a dead session while its transcript is younger than this. |
| `max_per_project` | `5` | Most inactive sessions shown per folder, newest first. |
| `orphan_relist_secs` | `30` | Re-list an unchanged transcript directory at most this often. A new file invalidates the cache at once. |

## `[scan]`

| Key | Default | Meaning |
|---|---|---|
| `fs_fallback_interval_secs` | `2` | Rescan timer that catches process deaths and missed file events. |
| `usage_refresh_interval_secs` | `60` | How often the TUI reads the account's usage. |
| `usage_cache_ttl_secs` | `60` | How long a stored usage reading counts as fresh before the endpoint is asked again. |

## `[spend]`

| Key | Default | Meaning |
|---|---|---|
| `weekly_budget_usd` | `200` | What a calendar week of Claude Code may cost; Codex is not counted. The title bar draws the week's spend against it; nothing is stopped. `hal spend --reset` starts the count from zero in the middle of a week. |
| `refresh_secs` | `300` | How long a priced week counts as fresh before `ccusage` runs again. |

## `[ui]`

| Key | Default | Meaning |
|---|---|---|
| `status_msg_ttl_secs` | `5` | How long a status-bar message stays. |
| `pending_dispatch_timeout_secs` | `60` | How long a new session has to become idle before its queued prompt is dropped. |
| `cell_height` | `6` | Session card height, in rows. At 5 or less the card merges branch, model and id into one row. |
| `cell_width` | `42` | Minimum session card width; the grid fits `terminal width / cell_width` columns. |
| `show_planning_column` | `false` | Show the Planning column on the Tasks board. Hidden, its cards show under In Progress. |
| `keys` | `"ide"` | The key scheme: `"ide"` (arrows, `Ctrl+N`, `F2`, `Del`) or `"vim"` (`hjkl` and single letters). See [keybindings.md](keybindings.md). |
| `dim_unfocused` | `false` | Dim the side without the keyboard on the list-and-page tabs (Sessions' split layout, Builds, Agents). Off, the page's white frame or the list's brighter cursor row marks where typing goes. |
| `session_activity` | `false` | In the split layout, add a second row under each session that works, asks or waits: what it asks, what it last said, or where it stands. |
| `notify_questions` | `true` | Post a desktop notification when a session starts to ask something while hal's window is not in front. A session on hold stays silent. |
| `sessions_layout` | `"split"` | The Sessions layout hal opens on: `split`, `list` or `grid`. `v` still cycles it. |

## `[theme]`

| Key | Default | Meaning |
|---|---|---|
| `preset` | `"default"` | Palette: `default`, `nord`, `gruvbox`, `catppuccin` or `high-contrast`. |
| `border` | `"rounded"` | Card, column and popup frames: `rounded`, `plain`, `thick` or `double`. A card that needs you draws thick, or double when every border is thick. |
| `spinner` | `"braille"` | Work-in-flight glyph: `braille`, `dots`, `line`, `arc` or `static`. |
| `state_dot` | `"circle"` | Session and agent state glyph: `circle`, `diamond`, `square` or `ring`. |
| `blink` | `true` | A working session's dot blinks. Off, it stays the working colour, and looks like one whose turn is over while a command still runs. |

### `[theme.colors]`

Each key replaces one colour of the preset. A colour is a name (`green`,
`light-blue`), an ANSI index (`0`–`255`) or `#rrggbb`.

| Key | Colours |
|---|---|
| `working`, `waiting`, `asking`, `failed`, `resting` | Session states: dots, attention borders, counts |
| `backlog`, `planning`, `running`, `review`, `done` | Tasks-board columns |
| `p1`, `p2`, `p3`, `p4` | Priority badges |
| `usage_low`, `usage_mid`, `usage_high` | Usage bars: under 50%, 50% and up, over 80% |
| `accent` | Folder paths, notes |
| `separator` | Dividers and idle card borders |
| `tag`, `kind` | Task `#tag` badges and the kind chip |
| `handoff`, `cold` | The handoff mark, the cold-cache snowflake |
| `selected_row`, `unfocused_row` | Cursor-row background, with and without the keyboard |
| `handoff_row`, `selected_handoff_row`, `unfocused_handoff_row` | Background of a row marked for handoff |

```toml
[theme]
preset = "nord"
border = "plain"

[theme.colors]
waiting = "#a3be8c"
p1 = "light-magenta"
```

## `[metrics]`

| Key | Default | Meaning |
|---|---|---|
| `min_growth_turns` | `20` | Assistant turns a session needs before context growth is scored. |
| `growth_threshold` | `6.0` | Flag a session when its peak context jump is at least this many times its median jump. |
| `top_interruptions` | `10` | Rows kept in the interrupted-tools list. |
| `top_growth_findings` | `10` | Rows kept in the context-growth list. |
| `top_peak_context_findings` | `10` | Rows kept in the peak-context list. |

## `[harness]`

Persistent agents (the Agents tab).

| Key | Default | Meaning |
|---|---|---|
| `enabled` | `true` | Run the agent supervisor inside the TUI. |
| `show_tab` | `true` | Show the Agents tab. It also stays hidden until `~/.hal/agents/` exists. |
| `refresh_secs` | `3` | How often the TUI rereads agent state (minimum 1). |

## `[inbox]`

The Inbox tab. It shows once there is a source.

```toml
[inbox]
poll_secs = 60
```

| Key | Default | Meaning |
|---|---|---|
| `poll_secs` | `60` | How often every source is asked again (minimum 10). `r` asks at once. |

### `[inbox.sources.<name>]`

A source runs one of two things: a `plugin` that hal ships, or your own
`command`, which answers as the [guide](guide.md#inbox-sources) says. Every
other key of the table is a setting, which the source reads as JSON from
`HAL_INBOX_SETTINGS`.

```toml
[inbox.sources.reviews]
plugin = "bitbucket-server"
url = "https://bitbucket.example.com"
token = { keychain = "bitbucket" }

[inbox.sources.mine]
command = "python3 ~/inbox.py"
```

A setting can be read when the source runs, so a token need not be in this
file:

| Written as | Read from |
|---|---|
| `{ env = "NAME" }` | the environment variable `NAME` |
| `{ keychain = "service" }` | the keychain item with that service: macOS `security`, Linux `secret-tool` |
| `{ keychain = "service", account = "name" }` | … and that account |

A setting that cannot be read fails the source with its name, before the
source runs. A source may keep files in `~/.hal/inbox/<name>/`
(`HAL_INBOX_STATE`).

#### `bitbucket-server`

Bitbucket Server and Data Center (not Bitbucket Cloud). The PRs section
lists every open pull request you review: drafts are left out, and so are
the ones you approved, until someone pushes after your approval. A pull
request's page lists the pushes since your last word on it (your approval,
review or comment), newest first: who pushed, each commit, and the files it
changes. A merge commit's files are not listed, and a rebase or force push
says how many commits it replaced. Before you say anything, the page shows
the newest push alone. The Merge section lists your own open pull requests
that can be merged (below). The Comments section lists the open threads that
wait on you, a group per pull request:

- On your own pull request, a thread waits on you when someone else has the
  newest word.
- On a pull request you review, a thread waits on you when you spoke in it
  and someone else has the newest word.

A number key reacts to a question with that keycap (:one:), `d` resolves the
thread (and its task, when its root is one), `e` explains the pull request.

| Key | Default | Meaning |
|---|---|---|
| `url` | required | The server, `https://bitbucket.example.com`. |
| `token` | required | Your HTTP access token. Write it as a secret (above). |
| `fixed` | none | Words that open a reply reporting a fix (`["Fixed", "Done in"]`): such a reply asks nothing of you. |
| `strip` | none | Bylines a tool signs comments with, left out wherever a comment is shown. |
| `explain` | none | A shell command that reads a prompt on stdin and prints Markdown, as `claude -p --model claude-sonnet-5-5`. Without it, `e` does nothing. Answers are kept until the title or description changes. |
| `agents` | none | Agents that post comments, under your name or another's (below). |
| `jira` | none | The Jira the pull requests are for (below). Without it, the Merge section waits on approvals alone. |

An agent is known by how it signs: `opens`, `ends` or both, each one text or
a list. A comment is the first agent's whose signature it carries, and is
shown without that signature (an `opens` that is a heading takes its whole
line). Each agent has a `role`:

| Role | What its comments mean |
|---|---|
| `fixer` | It answers reviewers on your pull requests. When it asks, it lists numbered options (`1. …`); its question waits on you, and a keycap reaction picks an option. Anything else it says asks nothing. With a fixer, the threads on your own pull requests that wait on it are counted ("3 with Claude"), not listed. |
| `reviewer` | It posts findings. A finding is not your word even under your name; on another's pull request it waits on that author. Its `tag`, a regular expression, lifts a label out of the finding: the groups it captures, joined by ` · `. |
| `bookkeeping` | No one's word, as a service account's: a thread it opens or ends is not listed. |

```toml
[[inbox.sources.reviews.agents]]
name = "Claude"
role = "fixer"
opens = "#### Automated Fix"
ends = "_by Claude_"

[[inbox.sources.reviews.agents]]
name = "Automated review"
role = "reviewer"
opens = "#### Review by "
tag = '^\*\*\[(\w+)\]\*\*'
```

A pull request of yours can be merged when every reviewer approved it (one
at least, drafts aside) and every Jira issue it is for lets it go. The
issues it is for are those Bitbucket links it to (title, branch, commits);
when it links none, the keys its description and comments name, an agent's
comment aside. A pull request with no issue (a plugin, an experiment, a
repository Jira does not track) waits on approvals alone. An issue lets it
go when one of the `ready` gates holds: the field's text begins with the
value, so a trailing emoji need not be written. Bitbucket's own merge
checks are not a gate, but the item says when they block it or the branch
conflicts. The item is keyed by the head commit, so one you marked seen
comes back with the next push.

| Key under `jira` | Meaning |
|---|---|
| `url` | Jira Server or Data Center, `https://jira.example.com`. |
| `token` | Your personal access token. Write it as a secret (above). |
| `ready` | The gates, each a `field` (its name, `Status` among them) and a `value`. At least one. |

```toml
[inbox.sources.reviews.jira]
url = "https://jira.example.com"
token = { keychain = "jira" }
ready = [
  { field = "Validation Strategy", value = "Developer Validation Only" },
  { field = "Status", value = "Ready for merge" },
]
```

## `[keymap.<place>]`

Your own keys, laid over the scheme `[ui].keys` picks. Each key of the table
is an action, each value its key or list of keys:

```toml
[keymap.sessions]
new_in = "ctrl+p"
close = ["del", "x"]
shell = []            # no key
```

`hal keys` prints every place and action with its current keys in this
form. [keybindings.md](keybindings.md#rebinding-keys) covers the key names
and the rules.

Unlike the rest of the file, a mistake here costs only its own entry: an
unknown place, action or key is skipped, shown in the status bar at startup
and listed by `hal keys`. A value that is neither a string nor a list of
strings still fails the whole file.

## Retired keys

These keys belonged to the removed Projects layer and Builds tab. hal still
accepts and ignores them, so an old file keeps loading: `[backlog]`,
`[auto_review]`, `[builds]`, `[ui].show_projects_tab` and
`[projects].default_orchestrator_agent`.
