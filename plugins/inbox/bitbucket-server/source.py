#!/usr/bin/env python3
"""hal's Inbox source for Bitbucket Server (Data Center): pull requests to
review, your own that can be merged, and comment threads that wait on you.

hal runs it with the settings of its `[inbox.sources.<name>]` table as JSON
in HAL_INBOX_SETTINGS (each setting is described in hal's
docs/configuration.md), and a folder of its own in HAL_INBOX_STATE.

What a thread's turn is lives in threads.py.

The PRs section lists every open pull request you review, drafts left out,
and those you approved left out until someone pushes after your approval.
Its key is `review/<project>/<repo>/<number>@<head>`, so one you marked seen
comes back with its next commit; its dot is green when you approved it,
yellow when you said it needs work and white before your word; and its
page lists the pushes since your last word on it (pushes.py). The Merge section lists your own open pull
requests that can be merged (merges.py), keyed `merge/<project>/<repo>/<number>@<head>`
the same way. The Comments section lists the threads whose
turn is yours, a group per pull request; a thread's key is
`<project>/<repo>/<number>/<root>@<newest>`.

    python3 source.py list                    # the listing, as JSON
    python3 source.py act <key> pick <n>      # react :n: to the question
    python3 source.py act <key> resolve       # resolve the thread, and its task
    python3 source.py explain <key>           # what its pull request solves, plainly
"""

import faulthandler
import functools
import hashlib
import itertools
import json
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import merges
import pushes
import threads
from bitbucket import Bitbucket

KEYCAPS = {n: s for s, n in threads.NUMBERS.items()}
# The first line worth reading as a title: not a heading, a bold tag or blank.
NOISE = re.compile(r"^(#+\s|\*\*\[\w+\]\*\*|\s*$)")

# The two parts of the list, each with its Nerd Font (Octicons) glyph.
PRS = {"name": "PRs", "icon": ""}
MERGE = {"name": "Merge", "icon": ""}
COMMENTS = {"name": "Comments", "icon": ""}

STATUS = {"APPROVED": "approved", "NEEDS_WORK": "needs work", "UNAPPROVED": "not reviewed"}
# A pull request's dot, by my word on it: green only once I approved.
COLOR = {"APPROVED": "green", "NEEDS_WORK": "yellow"}
UNREVIEWED = "white"


class Settings:
    def __init__(self, raw):
        missing = [k for k in ("url", "token") if not raw.get(k)]
        if missing:
            raise SystemExit("set {} under the source's table in config.toml".format(" and ".join(missing)))
        self.bitbucket = Bitbucket(raw["url"], raw["token"])
        try:
            self.rules = threads.Rules(raw)
        except ValueError as e:
            raise SystemExit(str(e)) from e
        try:
            self.tracker = merges.Tracker(raw["jira"]) if raw.get("jira") else None
        except ValueError as e:
            raise SystemExit(str(e)) from e
        self.explain = raw.get("explain")
        self.state = Path(os.environ.get("HAL_INBOX_STATE") or Path.home() / ".hal/inbox/bitbucket-server")

    @staticmethod
    def from_env():
        return Settings(json.loads(os.environ.get("HAL_INBOX_SETTINGS") or "{}"))


def headline(text):
    """A comment's first line of prose."""
    lines = [line for line in text.splitlines() if not NOISE.match(line)]
    line = lines[0] if lines else text
    # A title is plain text: emphasis marks are noise in a one-line list.
    return re.sub(r"\*\*|__", "", line).strip()


def pull_request(pr):
    target = pr["toRef"]["repository"]
    return {
        "project": target["project"]["key"],
        "repo": target["slug"],
        "number": pr["id"],
        "title": pr["title"],
        "url": pr["links"]["self"][0]["href"],
        "author": pr["author"]["user"]["slug"],
    }


def named(pr):
    """A pull request as the list names it: `Title (#12)`; its repository
    is the project heading over it."""
    return "{} (#{})".format(pr["title"], pr["number"])


def comment(c, me):
    """One comment as hal draws it."""
    mine = threads.yours(c, me)
    return {
        "who": "You" if mine else c["agent"] or c["name"],
        "mine": mine,
        "agent": c["agent"] is not None,
        "tag": c["tag"],
        "text": c["said"],
        "at": c["at"] // 1000 if c.get("at") else None,
    }


def item(pr, thread, me, settings):
    """One thread as an Inbox item."""
    root, newest = thread["comments"][0], thread["comments"][-1]
    where = thread["path"].rsplit("/", 1)[-1] if thread["path"] else None
    if where and thread["line"]:
        where += ":{}".format(thread["line"])
    asked = threads.asks(newest)
    # A question is about the root's point; anyone else's word is the news.
    said = root if asked else newest
    return {
        "key": "{}/{}/{}/{}".format(pr["project"], pr["repo"], pr["number"], thread["key"]),
        "kind": "question" if asked else "reply",
        "title": headline(said["said"]),
        "where": where,
        "who": comment(newest, me)["who"],
        # Bitbucket's own comment links: the overview, scrolled to the comment.
        "url": "{}/overview?commentId={}".format(pr["url"].removesuffix("/overview"), newest["id"]),
        "comments": [comment(c, me) for c in thread["comments"]],
        "picks": threads.options(newest["text"]) if asked else 0,
        "resolvable": True,
        "explainable": bool(settings.explain),
    }


def group(activities, pr, me, settings):
    """A pull request's threads that wait on me, or None for none."""
    rules = settings.rules
    found = [t for t in threads.threads(activities, rules) if threads.open_for_review(t)]
    if pr["author"] == me:
        turns = [threads.turn_on_my_own(t, me, rules) for t in found]
        mine = [t for t, turn in zip(found, turns) if turn == "me"]
        with_fixer = turns.count("fixer")
    else:
        mine = [t for t in found if threads.turn_as_reviewer(t, me, rules)]
        with_fixer = 0
    items = sorted((item(pr, t, me, settings) for t in mine), key=lambda i: i["kind"] != "question")
    if not items and not with_fixer:
        return None
    return {
        "title": named(pr),
        "section": COMMENTS,
        "project": pr["repo"],
        "url": pr["url"],
        "note": "{} with {}".format(with_fixer, rules.fixer) if with_fixer else None,
        "items": items,
    }


def to_review(prs, me, history, settings, files):
    """The PRs section, a group per repository: one item per open pull
    request I review, keyed by its head commit. Not reviewed come first,
    newest first. `files(project, repo, commit)` reads a commit's paths."""
    with ThreadPoolExecutor(max_workers=8) as pool:
        found = list(pool.map(lambda raw: review(raw, me, history, settings, files), prs))
    return by_repo(found, PRS)


def to_merge(prs, history, settings):
    """The Merge section, a group per repository: one item per open pull
    request of mine that can be merged, keyed by its head commit; the one
    updated last first."""
    with ThreadPoolExecutor(max_workers=8) as pool:
        found = list(pool.map(lambda raw: mergeable(raw, history, settings), prs))
    return by_repo(found, MERGE)


def by_repo(found, section):
    """Items, each found as (item, repository, place in the order) or None,
    as a section's groups: one untitled group per repository."""
    found = sorted((f for f in found if f), key=lambda f: f[1:])
    return [{"title": "", "project": repo, "section": section, "items": [i for i, _, _ in in_it]}
            for repo, in_it in itertools.groupby(found, key=lambda f: f[1])]


def review(raw, me, history, settings, files):
    """One pull request to review as an item, with its repository and its
    place in the order; None for a draft, or one I approved that nobody
    pushed to since."""
    if raw.get("draft"):
        return None
    pr = pull_request(raw)
    activities = history[(pr["project"], pr["repo"], pr["number"])]
    head = raw["fromRef"]["latestCommit"]
    status = next((r["status"] for r in raw["reviewers"] if r["user"]["slug"] == me), "UNAPPROVED")
    # An approval outlives a push, so what is new to an approver is what
    # came after the approval, whatever they said since.
    since = pushes.last_word(activities, me, settings.rules,
                             actions=("APPROVED",) if status == "APPROVED" else pushes.WORDS)
    news = pushes.pushes(activities, after=since.at if since else 0)
    if status == "APPROVED" and since and not news:
        return None
    where = STATUS.get(status, status.lower())
    if since and news:
        where += " · " + pushes.counted(sum(p.commits for p in news), "new commit")
    author = raw["author"]["user"].get("displayName", pr["author"])
    commits = functools.partial(files, pr["project"], pr["repo"])
    return ({
        "key": "review/{}/{}/{}@{}".format(pr["project"], pr["repo"], pr["number"], head),
        "kind": "review",
        "title": named(pr),
        "explainable": bool(settings.explain),
        "where": where,
        "who": author,
        "url": pr["url"],
        "color": COLOR.get(status, UNREVIEWED),
        "body": review_page(raw, author, head, pushes.page(news, since, commits) if news else None),
    }, pr["repo"], (status != "UNAPPROVED", -raw["updatedDate"]))


def mergeable(raw, history, settings):
    """One pull request of mine that can be merged as an item, with its
    repository and its place in the order; None for a draft, one not every
    reviewer approved, or one an issue of which does not let it go."""
    if raw.get("draft") or not merges.approved(raw):
        return None
    pr = pull_request(raw)
    where = (pr["project"], pr["repo"], pr["number"])
    bitbucket, tracker = settings.bitbucket, settings.tracker
    found = merges.issues(bitbucket.issues(*where), raw, history[where], settings.rules, tracker) if tracker else []
    if merges.blocked(found):
        return None
    check = bitbucket.merge(*where)
    head = raw["fromRef"]["latestCommit"]
    gates = ["{} {}".format(i.key, i.gate.value) for i in found]
    if tracker and not found:
        gates = ["no issue"]
    if check.get("conflicted"):
        gates.append("conflicted")
    elif not check.get("canMerge", True):
        gates.append("checks block it")
    facts = ["[{}]({}): {}".format(i.key, i.url, i.gate) for i in found]
    facts += ["Bitbucket: " + v.get("summaryMessage", "a merge check vetoes it") for v in check.get("vetoes") or []]
    return ({
        "key": "merge/{}/{}/{}@{}".format(pr["project"], pr["repo"], pr["number"], head),
        "kind": "merge",
        "title": named(pr),
        "explainable": bool(settings.explain),
        "where": " · ".join(gates) or "approved",
        "who": raw["toRef"]["displayId"],
        "url": pr["url"],
        "body": page(raw, "You", head, facts),
    }, pr["repo"], (-raw["updatedDate"],))


def review_page(raw, author, head, pushed):
    """A pull request to review, as Markdown: who, where to, who said what,
    the pushes `pushed` I have not seen, and its description."""
    return page(raw, author, head, [], pushed)


def page(raw, author, head, more, pushed=None):
    """A pull request as Markdown: who wants what where, who said what,
    the `more` facts, the pushes `pushed`, and its description."""
    facts = [
        "**{}** {} `{}` in `{}`".format(author, "want" if author == "You" else "wants",
                                        raw["fromRef"]["displayId"], raw["toRef"]["displayId"]),
        "Head `{}`, updated {}".format(head[:11], pushes.when(raw["updatedDate"])),
        "Reviewers: " + ", ".join("{} ({})".format(r["user"].get("displayName", r["user"]["slug"]),
                                                   STATUS.get(r["status"], r["status"].lower()))
                                  for r in raw["reviewers"]),
    ] + more
    tasks = raw.get("properties", {}).get("openTaskCount", 0)
    if tasks:
        facts.append("{} open task{}".format(tasks, "s" if tasks != 1 else ""))
    description = (raw.get("description") or "").strip() or "_No description._"
    parts = ["\n".join("- " + f for f in facts), pushed, description]
    return "\n\n---\n\n".join(p for p in parts if p)


def listing(settings):
    bitbucket = settings.bitbucket
    me = bitbucket.me()
    raw = {role: bitbucket.dashboard(role) for role in ("AUTHOR", "REVIEWER")}
    prs = [pull_request(pr) for role in raw for pr in raw[role]]
    with ThreadPoolExecutor(max_workers=8) as pool:
        histories = list(pool.map(lambda pr: bitbucket.activities(pr["project"], pr["repo"], pr["number"]), prs))
    history = {(pr["project"], pr["repo"], pr["number"]): h for pr, h in zip(prs, histories)}
    groups = [g for g in (group(h, pr, me, settings) for pr, h in zip(prs, histories)) if g]
    # By repository; in one, questions first: they are answered with one key.
    groups.sort(key=lambda g: (g["project"], not any(i["kind"] == "question" for i in g["items"]),
                               not g["items"], g["title"]))
    files = pushes.Files(bitbucket, settings.state / "commits")
    return {"groups": to_review(raw["REVIEWER"], me, history, settings, files.of)
            + to_merge(raw["AUTHOR"], history, settings) + groups}


def act(settings, key, action, *args):
    project, repo, number, thread = key.split("/", 3)
    root, newest = (int(part.split("+", 1)[0]) for part in thread.split("@", 1))
    if action == "resolve":
        return resolve(settings.bitbucket, project, repo, int(number), root)
    if action != "pick":
        raise SystemExit("unknown action: " + action)
    keycap = KEYCAPS.get(int(args[0])) if args and args[0].isdigit() else None
    if not keycap:
        raise SystemExit("pick takes 1-9")
    settings.bitbucket.react(project, repo, int(number), newest, keycap)
    fixer = settings.rules.fixer
    return "picked {}{}".format(args[0], " — {} takes it from here".format(fixer) if fixer else "")


def resolve(bitbucket, project, repo, number, root):
    """Resolve the thread under `root`. A root that is an open task is
    resolved as a task too: an open task would still block the merge."""
    current = bitbucket.comment(project, repo, number, root)
    fields = {"threadResolved": True}
    if current.get("severity") == "BLOCKER" and current.get("state") == "OPEN":
        fields["state"] = "RESOLVED"
    bitbucket.transition(project, repo, number, root, **fields)
    return "resolved — {}#{} is done with it".format(repo, number)


BRIEF = """\
Below is a pull request: its title, its description and the paths it changes.
Explain to a busy reviewer what exactly this pull request solves.

Write in the ASD-STE 100 style: short sentences, one idea in each, simple
common words, active voice. Say first what was wrong or missing before this
change, then what is different after it, then what the reviewer must look at
or decide, if anything. Reduce the number of concepts the reader must hold.
Do not retell the code: no class or method names unless the whole change is
about one. Aim for 2-3 short paragraphs, 8 sentences at most. Reply with the
explanation in Markdown and nothing else.
"""


def explain(settings, key):
    """What the pull request of the item `key` solves, in plain words: the
    `explain` command's answer, kept in the state folder until the title or
    description changes."""
    if not settings.explain:
        raise SystemExit("set explain under the source's table in config.toml")
    project, repo, number = re.sub(r"^(review|merge)/", "", key).split("/")[:3]
    number = number.split("@", 1)[0]
    bitbucket = settings.bitbucket
    pr = bitbucket.pull_request(project, repo, number)
    title, description = pr["title"], (pr.get("description") or "").strip()
    digest = hashlib.sha256("{}\n{}".format(title, description).encode()).hexdigest()
    explained = settings.state / "explained"
    cached = explained / "{}-{}-{}.json".format(project, repo, number)
    if cached.exists():
        kept = json.loads(cached.read_text())
        if kept.get("hash") == digest:
            return kept["text"]
    paths = bitbucket.changes(project, repo, number)
    prompt = "{}\n\n# {}\n\n{}\n\n## Changed paths\n\n{}".format(
        BRIEF, title, description or "_No description._", "\n".join("- " + p for p in paths))
    explained.mkdir(parents=True, exist_ok=True)
    done = subprocess.run(settings.explain, shell=True, input=prompt, capture_output=True, text=True,
                          timeout=280, cwd=settings.state)
    text = done.stdout.strip()
    if done.returncode != 0 or not text:
        said = done.stderr.strip().splitlines() or ["exited {}".format(done.returncode)]
        raise SystemExit("explain: " + said[-1])
    fresh = cached.with_suffix(".tmp")
    fresh.write_text(json.dumps({"hash": digest, "text": text}))
    fresh.replace(cached)
    return text


def main(argv):
    if argv[:1] == ["list"]:
        json.dump(listing(Settings.from_env()), sys.stdout)
    elif argv[:1] == ["act"] and len(argv) >= 3:
        print(act(Settings.from_env(), *argv[1:]))
    elif argv[:1] == ["explain"] and len(argv) == 2:
        print(explain(Settings.from_env(), argv[1]))
    else:
        raise SystemExit(__doc__)


if __name__ == "__main__":
    # A crash in the interpreter (a signal, not an exception) still leaves
    # a trace on stderr, which hal shows and logs.
    faulthandler.enable()
    main(sys.argv[1:])
