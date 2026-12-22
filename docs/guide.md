# How hal works

How the Tasks board, deep links, persistent agents and account moves
behave. Keys are named as the default IDE scheme has them; see
[keybindings.md](keybindings.md) for both schemes; for settings see
[configuration.md](configuration.md); for verb syntax run `hal help <verb>`.

## Notes

From Sessions, press `Tab` for Notes. Press `Ctrl+N` (`a` or `n` in Vim),
type a title into the new outline row, then `Enter` to start writing (`Esc`
cancels). `F1` or `Ctrl+S` saves and
returns to the outline. `c` adds a subpage under the selection. Use `i` to
search over 6,800 Material Design icons by name (requires a Nerd Font v3).

Like Tasks, Notes shows the outline on the left and one page on the right.
Press `f` or click the page to edit its Markdown in place. Returning to the
outline displays the formatted note. On narrow screens only the focused
side is shown. See [Notes keys](keybindings.md#notes) for Vim editing,
search, moving branches, archiving and restoring.

A page can sit under one parent and still belong to several topics. While
writing, press `Ctrl+P`, search for a page and press `Enter` to insert a
relative Markdown link. Back in the outline, `b` shows outgoing links and
backlinks. Links follow the page through moves and renames; their visible
text stays as written.

To link a task, type `#` and part of its name, pick one with `↑` `↓` and
press `Tab`. Only `Tab` takes a task, so tags and headings are typed as
usual. This inserts `[name](#tk-…)`; reading the note shows the task's
current name, and `b` opens it on the board. Git sync carries notes, not
tasks: where the board lacks the task, the link shows the name it was
written with.

### Writing and reading Markdown

Notes, task descriptions and Inbox threads share a CommonMark parser with
GitHub-style tables, checklists, strikethrough, alerts, footnotes and links.
Tables align and wrap cells, switching to labelled fields on narrow screens.
Fenced code uses the language after the opening backticks for highlighting;
unknown languages stay literal. Images are shown as references, not fetched.
HTML is inert. Source line breaks are preserved for terminal readability.

`Ctrl+G` while writing a note toggles live preview in the **same panel**.
The block under the cursor stays editable Markdown, with the rest rendered.
A whole table, list or fenced block is edited together. Toggle again for
plain source with syntax colors. The choice lasts for the current run.

Try pasting this in a page called `Coffee`:

```markdown
# Brewing

> [!TIP]
> Grind just before brewing.

| Method | Coffee | Water |
| :--- | ---: | ---: |
| Filter | 15 g | 250 g |
| Espresso | 18 g | 36 g |

- [ ] Compare both methods #coffee

See [[Coffee#Brewing|the recipe]].
```

While reading, `o` jumps to headings or footnotes, `z` folds a section
until its next peer or parent heading, and `Space` picks a checkbox to
toggle. Clicking a checkbox also toggles it. Only the Markdown marker changes.
`t` lists tags across pages, excluding code examples. `b` follows links,
including `[[Page]]`, `[[Page#Heading]]` and `[local](#heading)`; `Alt+Left`
and `Alt+Right` go back and forward. HTTP(S) links open externally only
when chosen. Wiki links use unique titles, so use the stable `Ctrl+P` links
when names may change. A `?` marks a missing or ambiguous destination.

### Trash

In the outline, press `x`, then `y` to move the selected note and **all its
children**, including collapsed branches, to Trash. The confirmation shows
how many notes will move. `n`, `Esc` or `q` cancels.

Press `R` (`u` in Vim or `Ctrl+Z` in IDE also works), search by the name of
a note or one of its children, then press `Enter` to restore the whole
branch. It returns to its original parent when available, otherwise to the
root. Children deleted separately keep their own deadlines.

Trash retains notes for 30 days. The next time Notes opens or reloads
(`F5`) after that deadline, hal permanently removes the expired entries
and their Markdown files. Older archives without deletion dates remain
restorable and aren't automatically purged.

### Git sync

Enable [the optional Git remote](configuration.md#notes--optional-git-sync)
on each computer. Back up existing notebooks first. Initial sync combines
both sides by page ID, not title. An empty repository is fine. Use one repo
and branch for all devices; switching destinations publishes the local
notebook to the new destination, not a separate notebook.

The TUI checks on startup, after changes and periodically. `F5` reloads and
requests sync. The bottom of the sidebar reports pending, syncing, success
or retry. Open editors and pickers defer incoming changes. Saves work offline:
the next successful check reconciles the files on disk, including after a
restart. There is no separate daemon while hal is closed.

- Different pages, independent metadata changes and non-overlapping lines
  merge automatically. Concurrent competing orders prefer the remote order.
  A move that would create a cycle or hide a new page under Trash is repaired
  by moving a page to the root.
- When both sides change the same text, the incoming version stays at the
  original ID. Search `/` for `sync conflict` to find the local copy, merge
  what you want into the original and trash the copy. Editing against a
  deletion also preserves a visible copy. hal never inserts Git conflict
  markers in a note.
- hal never force-pushes. A push race retries on the next check. A rewritten
  or missing previously synced branch, an invalid notebook or an unrecognized
  file inside `hal-notes/` stops sync. Fix the remote and press `F5`.
- Deletion and restoration propagate. The 30-day Trash deadline removes the
  current files, **not** commits already stored in Git history. Keep your
  repository private and use only trusted collaborators.

### Storage

Pages are plain `~/.hal/notes/<id>.md` files. `tree.json` stores their
order, titles, icons, parent IDs and Trash metadata separately. This leaves
room for other indexes over the same pages without rearranging your tree.
The notebook is independent of task attachments and `hal board notes`.
There is no authorship check or automatic sharing with agents.

`F5` in the outline reloads from disk. If another editor changed a page
while you were writing, hal keeps your editor open and writes a separate
`*.draft.md` recovery copy instead of overwriting the other version.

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
field for each: `Enter` saves, `Shift+Enter` breaks a line, `Tab` moves on and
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
an agent costs nothing. With two hals open, the first one supervises and the
other takes over when it quits; the runs use the account of the one that
supervises.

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

## What a session is doing

With `[ui].session_activity` on, a second row under each session's name in the
split layout says what goes on in it. The same text is in `hal session list`:

- While it works: how its newest reply ends.
- While it asks: the question, or what a permission is for. hal reads it off
  the session's screen, so a Codex session that waits for a permission turns
  blue too, though Codex writes that nowhere.
- Once it stopped: Claude Code's own recap of where it stands, written after a
  few minutes alone, or else how its last reply ends.

A steady white dot is a session whose turn is over while a command or monitor
it started still runs. It may go on by itself, so it does not count as waiting
for you; but it can also be a dev server that never ends.

When a session starts to ask while hal's window is not in front, a desktop
notification says so (`[ui].notify_questions`).

Scripts and agents get the same from `hal session list`, `read`, `send` and
`wait` (see `hal help session`). An agent that looks after others waits for
the next one that stops instead of reading every screen on a timer:

```sh
hal session wait --as lead --until question,waiting
```

That wait passes over a session with a steady white dot, so one that is done
but left a dev server running is never reported. Add `background` to `--until`
to hear of those too, or look at `hal session list` now and then.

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
also told to continue. One whose turn was over while a command or monitor
still ran (the steady white dot) is told that these stopped, and to start
again what it still needs; on hold, it is resumed without that message.
hal-code, which takes no opening prompt, is only resumed. A terminal comes
back as a new shell in the same folder. An agent with no transcript yet has
nothing to resume and stays closed.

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
