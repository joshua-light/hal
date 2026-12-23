# Resource broker

The resource broker decides which subscription account runs the session
working a task, and keeps that session alive across account limits. It ships
inside `hal` as `hal resource …` and needs Python 3.11+ and tmux. Its
configuration is `~/.hal/resources.toml`;
[contrib/resources.toml](../contrib/resources.toml) is the annotated example.

- **Accounts** are separate Claude or Codex homes, each with its own login.
- **Profiles** pair an exact model and effort with the accounts that may run
  it. A Claude profile with `model = "default"` and no effort pins neither:
  its session runs on the account's own settings, as one you start by hand
  does, and only the account-wide quota windows apply to it.
- **Routing** picks profiles by task kind and role. The `task` skill has two
  roles, `implementation` and `verification`. A kind with no route of its
  own for a role falls back to `[routing.default.<role>]`; the broker
  refuses a role only when neither exists.
- **Hosts** are where commands run (`main`, `wh`). **Resources** are things
  on them only one session may use at a time, such as a checkout or a phone.
  Routing ignores resources: a session claims what its work needs.

## One session per task

A task has one worker at a time. `hal resource start` returns the live
worker when one exists in the same role and folder. When the live worker has
another role or folder, `start` is a hand-over: it stops the old worker and
launches the new one. The card's notes carry the context
between them.

```sh
hal resource start --task tk-ID --kind tps --role implementation --cwd /repo --prompt '…' [--title TEXT]
hal resource status [--worker ID]
hal resource stop --worker ID [--reason TEXT]
hal resource stop --task tk-ID [--reason TEXT]   # every worker of a finished card
hal resource retry --worker ID     # a blocked worker, once you know why it exited
hal resource select --kind KIND --role ROLE   # preview an allocation
```

A worker's session is named at birth: `--title`, else the card's title,
else `Task: <card text>`. A Claude session is named before launch, a Codex
session once its id is known. hal never overwrites a name, so a session
resumed on another account keeps a name you gave it.

A `hal://task?…` link reaches the broker the same way: with accounts
configured, no `--agent`, and a known kind (`&kind=`, or an earlier broker
worker on the card), `hal open` starts it through `resource start`.

## Resources

```toml
[hosts.main]
[hosts.wh]
ssh = "workhorse"

[resources.main-tps]
host = "main"
description = "TPS checkout + Unity Editor on this machine"
group = "Checkouts"
[resources.wh-tps]
host = "wh"
description = "TPS checkout + Unity Editor on the workhorse"
group = "Checkouts"
[resources.android]
host = "wh"
description = "Android phone, for installing and running a client build"
group = "Devices"
```

The config lists what exists and where, not who needs it. Only the session
doing the work knows that: a Grafana check and an on-device test are both
`tps` verification, and only one needs a phone. So a worker starts holding
nothing and claims what it needs:

```sh
hal resource claim android --wait 300 --skill device-test   # the complete set the work needs
hal resource release [NAME...] [--as NAME]   # as soon as it is done, or to stop waiting
hal resource list                       # who holds what, and the queue
```

A claim is all or nothing, first come first served: it is granted only when
every resource in it is free and nobody asked earlier for any of them.
Partial grants are how two sessions deadlock. For the same reason a claim
names the complete set; claiming a different set gives back what the worker
holds until the new set can be granted whole. A waiting card reads
`waiting for a resource`.

Holding follows the live sessions; there is no stored lock or lease. A
session that ends holds nothing, even if it forgot to release. A quota
replacement keeps what its predecessor held, because it continues the same
work.

Write each `description` for someone who knows the work, not the hardware:
it is the only thing that tells a session whether it needs the resource. A
resource on a remote host comes with the host's `ssh` name; the session still
runs in tmux here and reaches the host over SSH. Holding `android` does not
hold `wh-tps`, although both live on `wh`.

`group` is optional and only for reading: the Resources tab lists the
resources of a group under its name, with how many of them are free. Any name works;
resources without one stand last, under `Other`. `hal resource list`
repeats it; claims do not look at it.

### Sessions the hub did not launch

A terminal, an editor's agent or a hand-started `claude` claims as a
**guest**. It names itself once; after that, its process is its identity:

```sh
hal resource claim main-tps --as 'reviving TPS-21146' --wait 300
hal resource release
```

A guest shares the workers' queue and shows in `resource list` under its
name. It gets no account, no card and no replacement; the hub only lends it
a resource. The hold ends with the claiming process: the broker walks up past
shells and `hal` itself to find the session's process, and `--pid` names
it when that walk would guess wrong.

A release is found the same way, and when it runs from some other process —
an agent's commands do not always come from the one that claimed — `--as`
finds the guest by the name it claimed under instead. A release names what it
hands back and what it no longer waits for alike, so a claim still in the
queue is withdrawn by the same command that would have handed it back.

## Usage history

The broker keeps a ledger of every hold, so the TUI's **Resources** tab can
show how well each resource is used. Every save compares the new state with
`~/.hal/resources/holdings.json`, the holds and queued claims of the last
save, and appends each one that ended to `ledger.jsonl`:

```json
{"type": "hold", "resource": "android", "holder": "tk-12", "who": "worker",
 "kind": "tps", "role": "verification", "skill": "device-test",
 "start": 1796700000.0, "end": 1796703600.0, "waited": 240.0,
 "ended": "exit", "idle": 1500.0, "tools": 42}
```

- `ended` is `release` when the session handed it back, `exit` when the
  session ended still holding it. A queued claim taken back is a
  `"type": "wait"` line, `ended` `withdrawn` or `exit`.
- `idle` is the time no tool ran: gaps over two minutes between one tool's
  end and the next one's start, plus the time from the last tool to the
  release. The broker's hook sees both ends of every tool call, so a long
  build counts as busy. It is `null` for guests, which have no hook.
- `skill` is the `--skill` the claim named. Without one the tab credits the
  hold to the worker's kind and role, or the guest's name.

The first save after an upgrade seeds the ledger from the workers' own
events. Guests left no history, and holds from then have no idle time.

The tab shows each resource as a card: its border says free, held or
queued on, its chip how busy the window was, and its chart when. The
selected resource opens below: who held it and for how long, and advice
when a holder sat idle on it (claim later, release sooner), never released
it (add `hal resource release`), or kept others waiting.

## Replacement from the transcript

Each worker runs with the broker's `PreToolUse` hook. It records the
provider session id and transcript path, and notes the account's quota for
the agent. It blocks nothing.

When the account reaches `stop_percent`, or the transcript shows a native
usage-limit error, the supervisor stops the session, puts the account's
quota pool on cooldown until its window resets, picks another account and
relaunches:

- **Claude to Claude** resumes the same session. The transcript is copied
  into the new account's `projects/`, and `--resume` continues it.
- **Every other pairing** (Codex, or across providers) hands off: a fresh
  session whose opening prompt names the old transcript. A generation that
  died before writing a transcript passes on the one it was given.

There are no checkpoint files and no model call to prepare. `hal resource
supervise` runs one supervisor pass; the TUI's `R` key applies the same rules
by hand.

Defaults: warn the worker at 80%, start nothing new on an account at 85%,
replace at 95%. An unexplained exit marks the worker `blocked` rather than
retrying: inspect it, then `retry`. A worker whose tmux server is gone (a
crash, a `kill-server`, a reboot) did not exit: it continues from its
transcript on the next pass, as after a dry account, and its opening prompt
says why. Each worker records the server it runs on, and every launch sets
`exit-empty off`, so a session gone from a live server is always an exit.
`max_attempts` bounds relaunches.

## Account health

`hal resource accounts` shows each account's health and quota. A Claude
account can take a worker when `hal usage --home DIR` reports it `ready`,
its usage is below `start_percent`, and fewer than `max_workers` of its
workers are live. A route may set its own `start_percent`; the higher of the
two applies:

```toml
[routing.prod-alert.implementation]
profiles = ["sonnet-medium-work", "sonnet-medium"]
start_percent = 94   # a page may spend the reserve ordinary work leaves alone
```

That only raises the start ceiling. It never lowers an account's reserve,
and `stop_percent` still replaces the worker.

The usage store reads Claude Code's OAuth access token and never refreshes
it; Claude Code does that on its next real request. So an idle account's
token lapses and would read `login_required` forever. The broker tells a
lapsed token from a missing login by `token_expires_at`: a lapsed token gets
one trivial `claude -p` on the cheapest model, and the account reads
`unknown` until the store asks again. A missing login stays
`login_required`.

## On the card

While it matters, the task card shows the broker's state:
`waiting for subscription capacity`, `changing worker account` or
`worker needs recovery`. A running worker shows nothing, and only you move
a card to Done.

## Setup

```sh
cargo build --release
python3 contrib/install-resources.py --binary target/release/hal --share-tools --marketplace example-tools --watchdog
```

The installer copies the example config to `~/.hal/resources.toml` if
none exists. `--share-tools` copies plugin and tool settings from the
default profiles to the second ones (`--marketplace` names which plugin
marketplaces to share; repeat it for more). It never copies credentials, so
each account keeps its own login. `--watchdog` (macOS only) installs the
launchd job `local.hal.resources`, which runs `hal resource supervise`
every 30 seconds, so replacement works while the TUI is closed. A pass prints
one line with the workers it changed, or its error, and nothing when nothing
changed. Its output goes to `~/.hal/resources/supervisor.log` and
`supervisor-errors.log`; a file over 10 MB becomes `<name>.1`, replacing the
one before.

Every account also appears as a hub agent under its own name. An
`[agents.<id>]` table pins an agent to an account with `account = "cc-1"`,
and a persistent agent pins one with `[run].account`.

## Tests

```sh
python3 -m unittest discover -s broker/tests -p 'test_resource*.py'
cargo test --workspace --no-fail-fast
```

The tmux test launches fake providers on a private socket and spends no
quota. It checks profile isolation and a real replacement that resumes the
first generation's transcript.
