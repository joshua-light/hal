"""Pushes to a pull request's branch, as its activity records them, and the
last word a reviewer said, which tells which pushes are news to them.

Bitbucket records each push as a RESCOPED activity: who pushed, the commits
it added and the ones it took away. One that moves only the target branch is
no push and is left out. A push that takes commits away rewrote the branch (a
rebase, a force push). A commit with two parents is a merge: its files are
another branch's work, so they are not listed.

A reviewer's word is an approval, a review or a comment of their own; a
comment an agent signs under their name is not one (see threads.py).
"""

import json
import time
from collections import namedtuple

# The actions that are my word on a pull request, and how a heading names each.
WORDS = {"APPROVED": "your approval", "REVIEWED": "your review", "UNAPPROVED": "your review",
         "COMMENTED": "your comment"}
SHOWN = 5   # pushes on a page
FILES = 10  # paths under a commit

Word = namedtuple("Word", "at what")


def when(ms):
    """A Bitbucket time (ms) as a page shows it: `04 Dec 10:12`."""
    return time.strftime("%d %b %H:%M", time.localtime(ms / 1000))


def counted(n, noun):
    return "{} {}{}".format(n, noun, "" if n == 1 else "es" if noun.endswith("sh") else "s")


def last_word(activities, me, rules, actions=WORDS):
    """My newest word among `actions`, or None when I said nothing."""
    mine = [a for a in activities
            if a["action"] in actions and a["user"]["slug"] == me
            and not (a["action"] == "COMMENTED" and rules.agent(a["comment"]["text"]))]
    newest = max(mine, key=lambda a: a["createdDate"], default=None)
    return Word(newest["createdDate"], WORDS[newest["action"]]) if newest else None


class Push:
    def __init__(self, activity):
        added, removed = activity.get("added") or {}, activity.get("removed") or {}
        self.at = activity["createdDate"]
        self.who = activity["user"].get("displayName", activity["user"]["slug"])
        self.added = added.get("commits", [])
        # Bitbucket lists only so many commits of a push; `total` counts them all.
        self.commits = max(added.get("total", 0), len(self.added))
        self.removed = removed.get("total", 0)

    def markdown(self, files):
        """The push as Markdown lines: what happened, then each commit it
        brought, with the paths it changes from `files(commit id)`."""
        if self.removed:
            did = "rewrote the branch: {} in place of {}".format(counted(self.commits, "commit"), self.removed)
        else:
            did = "pushed " + counted(self.commits, "commit")
        lines = ["**{}** {} · {}".format(self.who, did, when(self.at))]
        for commit in self.added:
            subject = commit["message"].split("\n", 1)[0].strip()
            if len(commit.get("parents", [])) > 1:
                lines.append("- `{}` {} _(merge)_".format(commit["displayId"], subject))
                continue
            lines.append("- `{}` {}".format(commit["displayId"], subject))
            paths = files(commit["id"])
            lines += ["  - `{}`".format(p) for p in paths[:FILES]]
            if len(paths) > FILES:
                lines.append("  - _and {} more_".format(len(paths) - FILES))
        if self.commits > len(self.added):
            lines.append("- _and {} more_".format(self.commits - len(self.added)))
        return lines


def pushes(activities, after=0):
    """The pushes after `after` (ms), newest first."""
    found = [Push(a) for a in activities
             if a["action"] == "RESCOPED" and a.get("fromHash") != a.get("previousFromHash")
             and a["createdDate"] > after]
    return sorted(found, key=lambda p: -p.at)


def page(news, since, files):
    """The pushes a reviewer has not seen, as Markdown: those after their
    last word `since`, or only the newest when they said nothing yet."""
    if since:
        heading = "{} since {}, {}".format(counted(len(news), "push"), since.what, when(since.at))
    else:
        news, heading = news[:1], "Latest push"
    lines = ["### " + heading, ""]
    for push in news[:SHOWN]:
        lines += push.markdown(files) + [""]
    if len(news) > SHOWN:
        lines.append("_{} before these are not shown._".format(counted(len(news) - SHOWN, "push")))
    return "\n".join(lines).rstrip()


class Files:
    """The paths each commit changes. A commit never changes, so its paths
    are read once and kept in `folder`."""

    def __init__(self, bitbucket, folder):
        self.bitbucket = bitbucket
        self.folder = folder

    def of(self, project, repo, commit):
        kept = self.folder / "{}.json".format(commit)
        if kept.exists():
            return json.loads(kept.read_text())
        paths = self.bitbucket.commit_changes(project, repo, commit)
        self.folder.mkdir(parents=True, exist_ok=True)
        fresh = kept.with_suffix(".tmp")
        fresh.write_text(json.dumps(paths))
        fresh.replace(kept)
        return paths
