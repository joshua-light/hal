# How hal works

How the Tasks board, deep links, persistent agents and account moves
behave. Keys are named as the default IDE scheme has them; see
[keybindings.md](keybindings.md) for both schemes; for settings see
[configuration.md](configuration.md); for verb syntax run `hal help <verb>`.

## Tasks board

The board has four columns: To-Do, In Progress, Review and Done. A fifth,
Planning, appears with `[ui].show_planning_column = true`; hidden, its cards
show under In Progress. Each card is a hand-editable
`~/.hal/tasks/<task-id>/state.json`.

You can check cards off by hand, or hand one to an agent:

1. `s` picks a folder and spawns a detached session there. The agent is told
   to investigate and present a plan first, and the card moves to Planning.
2. `Space` sends "Proceed with the implementation." and moves the card to
   In Progress. If the session died, hal resumes it first.
3. `Enter` attaches the agent's pane, resuming the session if needed.
4. The agent opens a pull request and notes it on the card with `PR:`. That
   note moves the card to Review.

Moving a card to Done closes its live session but keeps the binding, so `Enter`
on a Done card still reopens the transcript. Cards whose agent waits on you
float to the top of Planning and In Progress.

The split's list folds Done into one header with its count; `D` shows the
cards, and `D` again hides them. The kanban board (`v`) always shows Done.

### Notes are the record

A note is text attached to a card: `p` pastes one, `hal board note` adds
one from a script, and `hal board notes` reads them back. A task session
writes its brief, its branch and its verification results as notes, so the
next session, or you, reads them on the card. The note's first word matters:

- `Waiting:` or `Needs you:` makes the card say `waiting on you: <question>`.
- `PR:` moves the card to Review and makes it say `PR ready: <link>`.
- A later note supersedes an earlier one.

A card that still asks a question refuses the first press of Done. Answer it
with a note (`Decided: …`), or press Done again to close it anyway.

A session finishes its own card with `hal board done --task ID --text NOTE`:
the note is its closing record, the card moves to Done, and the card's broker
workers stop, so the session ends a few seconds later. A card that still asks
a question is refused here too, with no second press to override it.

### Kinds

A kind is a word from `[tasks].kinds` naming the deliverable (`T` picks it).
hal never interprets it: it stores the word and passes it on in `&kind=`,
so a routing agent can place the card without asking. The one exception is
`[tasks].handover_kinds`, the kinds worked by two sessions in sequence (one
builds, one verifies). A `role=verification` link for a card of any other
kind is refused.

### Stats, priority, recovery

Done cards show tokens and cost across every session that worked the task,
refreshed every 30 seconds; the card's page shows the exact totals. `~$` marks an
estimate at the Metrics tab's rates, and a model without known pricing shows
`cost unavailable`. These are usage costs, not subscription charges.

Columns sort by priority first (P1–P4). A card has a name, a Markdown
description and attachments. The editor (`Ctrl+N`/`a` adds, `e` edits) has a
field for each: `Enter` breaks a line, `Tab` moves on, `Ctrl+S` saves and
`Ctrl+E` opens the card in `$EDITOR`. The name reads `#tag` and `!1`–`!4`, so
`fix the parser #bug !1` makes a tagged P1 card; a card with no name shows
its description's first line. The description is saved as
`~/.hal/tasks/<id>/task.md`, and an agent assigned the card gets all of it,
plus the path of every attachment, in its first message.

The tab opens on a split, as Sessions does: every card in a list on the
left, the selected card's page on the right, with its description rendered
as Markdown and its attachments in a table that says what each is, who
added it (you or the agent), its size and its age. `f` moves the keyboard
into the page to edit the card in place; `Esc` (or `F1`, as on Sessions)
saves and hands it back.
`v` switches to the kanban board, where `f` opens the editor instead.

`Ctrl+Z` (`u` in the Vim scheme) undoes the last delete or clear. Every removed card is also appended to
`~/.hal/tasks-archive-v2.json`.

## Deep links

hal owns the `hal://` scheme: a browser button, a script or an agent
can start work with `hal open <url>`. There are four links.

- **review** spawns a session in the local checkout of a pull request's
  repository and asks for a light or full review. hal finds the checkout
  by repo name among bookmarks and known session folders, else reviews from
  home. `&post=<n>` lets the review post findings it is at least `n`% sure
  of without asking. A person clicking a button needs no such licence; an
  agent that starts reviews unattended does.
- **fix** files a `Fix: <title>` card whose first note is the brief, then
  spawns a session with standing orders to work through the pull request's
  review comments. It skips Planning, because the comments are the plan.
- **merge-target** is filed and started like a fix, as a `Merge Target:
  <title>` card, with standing orders to merge the pull request's target
  branch into its branch: no rebase, no force-push, conflicts resolved
  keeping both sides' intent, the author asked when one needs a decision.
- **task** starts a session for an existing card, bound to it, with
  `/task --task <id> …` as its prompt. It never changes the card's status. A
  live session for the card in the same folder gets the prompt instead
  (`"reused": true`).

A task link naming a `role` is a hand-over between the `task` skill's
sessions: it starts a fresh session and, once the command has reported,
closes the card's previous session in that folder. It needs at least one
note on the card, because the notes are the next session's brief. A link
naming another folder without a role starts a new session there and leaves
the old one running.

With accounts configured in `resources.toml` and no `--agent`, fix and
merge-target links and task links whose kind is known (`&kind=`, or an earlier broker worker on the
card) start through the resource broker. They run on an account with room
and move when it runs out. The broker also treats a change of folder as a
hand-over ([resource-management.md](resource-management.md)).

## Persistent agents

A persistent agent is a folder `~/.hal/agents/<name>/` with an
`agent.toml`. While the TUI runs, it supervises every enabled agent: an
inbox file, a poll command's output or a timer becomes one bounded
`claude -p` run with the spec's tools, permissions and budget. Between events
an agent costs nothing.

A polling agent can also list wakes (`trigger.wake = ["board"]`). A wake is
a "look now" with no payload: the poll runs within a second instead of at the
end of its interval, and still decides what counts as an event. The board
wakes `board` on every status change; a script wakes anything with
`hal wake <name>`. A run by hand (`p`, or `hal agent poke` with no event)
goes through the same door: a polling agent polls now and runs only on what
the poll prints.

Agents report with `hal agent note`. The Agents tab lists the agents, the
ones that run first and the paused or disabled ones after them, each by its
dot and name; the selected agent's page shows:

- **Runs**: each remembered run, with its transcript.
- **Artifacts**: the agent's notes; `Enter` opens a note's `--ref`.
- **Log**: `events.jsonl`, which records runs, poll failures, halts and edits
  made in the hub. It answers "why didn't it run?".
- **Settings**: model, effort, interval, budgets and more. Edits keep
  `agent.toml`'s comments, are validated, and apply on the next run.

An agent halts itself for four reasons, and two of them end by themselves:

- **Daily budget spent**: resumes at the next UTC midnight.
- **Account usage limit reached**: resumes when the limit resets. The event
  that hit the limit stays queued and runs first.
- **Total budget spent**, or **five failed runs in a row**: waits for you.

`Space` or `hal agent resume` ends any halt at once.

A run has no terminal, so it never shows on the Sessions tab. `Ctrl+N` (`n` in the Vim scheme) opens an
interactive session in the agent's folder, primed with why it last failed.
Commands and the folder layout: `hal help agent` and
[cli-reference.md](cli-reference.md).

## Inbox sources

The Inbox lists what waits on you in other tools, without hal knowing those
tools: each source under `[inbox.sources]` is a program hal runs. It is a
plugin hal ships (`bitbucket-server`, set up in
[configuration](configuration.md#inboxsourcesname)), or your own `command`.
Both speak the same protocol, and a plugin is no more than a command hal
wrote for you. A source reads its settings, the other keys of its table, as
JSON from `HAL_INBOX_SETTINGS`, and may keep files in the folder
`HAL_INBOX_STATE` names.

`<command> list` prints one JSON document:

```json
{ "groups": [ { "title": "repo#12 Fix the thing", "url": "https://…",
                "note": "2 with the fixer",
                "items": [ { "key": "repo/12/301@305", "kind": "question",
                             "title": "Should this be 3.0.0?",
                             "where": "server.js:69", "who": "Claude",
                             "url": "https://…", "body": "Markdown",
                             "comments": [ { "who": "You", "mine": true,
                                             "agent": false, "text": "…",
                                             "at": 1796219557 } ],
                             "picks": 3, "resolvable": true,
                             "explainable": true,
                             "done": false, "color": "yellow" } ] } ] }
```

A group may also name its `section`, as `{"name": "PRs", "icon": ""}`:
the list draws each section as a heading, with its icon and a count, and an
empty line before it; a group with an empty `title` puts its items straight
under that heading. A group may also name its `project`: inside a section,
groups in a row with the same project share one `󰉋 project ───` heading, as
sessions share their folder's, with an empty line between projects.

Only `key` and `title` are required. hal draws each group as a heading over
its items, and colours an item blue while it has `picks`, gray when it is
`done` (you did your part, as with an approved review) and green otherwise.
An item that names its `color` (a name, `0`–`255` or `#rrggbb`, as in
`[theme.colors]`) is drawn in that colour instead; one that is not a colour
fails the source's listing.
Beside the list, an item with `comments` is drawn as a thread: each comment
under a bar in its writer's colour (yours, an agent's, a person's), the
earlier ones dimmed, the page opened at the newest. An item without them
shows its `body` as Markdown, from the top.
A group's `note` is for what is not an item: work someone else has in hand.

The key names an item's state, not only the thing: when a thread gets a
new comment, its source gives it a new key. So `Space` marks an item seen,
which hides it until it moves on (`X` hides its whole group), and the hidden keys (`~/.hal/inbox.json`) are dropped once no
source lists them.

A number key on an item with `picks` runs `<command> act <key> pick <n>`,
and `d` on a `resolvable` item runs `<command> act <key> resolve`: the item
is done, and the source closes it where it lives. The first line an act
prints is the status line, and the source is asked again at once. `e` on an
`explainable` item runs `<command> explain <key>` and shows the Markdown it
prints in place of the item's page; `e` again shows the item. hal keeps the
answer while the item is listed, so the source is asked once; a source that
caches its answers (`bitbucket-server` keys them by the PR's description)
makes the next ask cheap too. Anything on stderr and a non-zero exit is an error: hal keeps the
source's last listing and shows the error's last line under the list.

## Handing off to a fresh session

`h` on the Sessions tab marks a session (light-blue border or gutter) and
takes its last reply. The next session you start — `Ctrl+N`, `N`, an agent
hotkey, `Ctrl+P`, `M` — opens with that reply typed into its input as
`<context>…</context>`, unsent. Add what to do with it and press Enter: a
fresh session that continues where the old one stopped, without compacting.
`h` on the marked session drops the mark.

## When tmux stops

Every session hal starts lives in a detached tmux session, so it outlives
hal and its terminal. When the tmux server itself stops (a crash, a
`tmux kill-server`, a reboot), hal starts its sessions again, the way an OS
reopens its apps after a reboot.

hal keeps a roster of the sessions it hosts in `~/.hal/roster.json`, with
the tmux server each one ran on. A session gone from a server that still
runs ended there (`/exit`, a removed card, a finished task), and hal lets it
go. A session whose server is gone was lost, and hal resumes it in the same
folder on the same agent. A session that was in the middle of a turn is
also told to continue; hal-code, which takes no opening prompt, is only
resumed. A terminal comes back as a new shell in the same folder. An agent
with no transcript yet has nothing to resume and stays closed.

For that rule to hold, hal sets the tmux server option `exit-empty off`:
the server keeps running when its last session ends. hal restarts lost
sessions at startup and every 10 s while it runs. A session that fails to
start three times is dropped. Each hal instance resumes only the Claude
sessions of its own `--claude-config-dir`. The resource broker brings its
task workers back by the same rule (see
[resource-management.md](resource-management.md)).

## Moving a session to another account

`R` on the Sessions tab continues a session on another subscription account,
for example when its account hits a usage limit. Claude to Claude copies the
transcript into the target account and resumes it natively. Every other
pairing starts a fresh session whose opening prompt names the old
transcript. These are the broker's replacement rules, applied by hand.
