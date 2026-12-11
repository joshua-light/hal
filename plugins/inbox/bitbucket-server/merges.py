"""Your pull requests that can be merged: every reviewer approved, and the
Jira issues the pull request is for let it go.

The issues a pull request is for are those Bitbucket links it to (from its
title, branch and commits). When it links none, they are the keys its
description and comments name; an agent's comment (`agents`, threads.py)
does not count, as a finding that quotes another branch names no issue of
this pull request. A pull request with no issue at all (a
plugin, an experiment, a repository Jira does not track) waits on approvals
alone; so does every pull request when no `jira` is set.

An issue lets its pull request go when one of the `ready` gates holds: a
field whose text begins with the gate's value, as `Validation Strategy`
begins with `Developer Validation Only`, or `Status` with `Ready for merge`.
Begins, so a value's trailing mark (an emoji, a note) need not be written.
Every issue must let it go: one that does not keeps the pull request out.
"""

import re
from collections import namedtuple

import jira as jira_

# A Jira key: `ABC-12`.
KEY = re.compile(r"\b[A-Z][A-Z0-9_]+-[1-9][0-9]*\b")

Issue = namedtuple("Issue", "key url gate")  # gate: the Gate that lets it go, or None


class Gate:
    """One reason an issue lets its pull request go: `field` holds `value`."""

    def __init__(self, setting):
        self.field, self.value = setting.get("field"), setting.get("value")
        if not self.field or not self.value:
            raise ValueError("each jira.ready gate takes a field and a value")

    def holds(self, fields):
        said = jira_.text(fields.get(self.field))
        return bool(said) and said.casefold().startswith(self.value.casefold())

    def __str__(self):
        return "{}: {}".format(self.field, self.value)


class Tracker:
    """Jira, with the gates that let a pull request go. Each issue is read
    once per listing: pull requests often share one."""

    def __init__(self, raw):
        missing = [k for k in ("url", "token") if not raw.get(k)]
        if missing:
            raise ValueError("set {} under jira".format(" and ".join(missing)))
        self.jira = jira_.Jira(raw["url"], raw["token"])
        self.gates = [Gate(g) for g in raw.get("ready") or []]
        if not self.gates:
            raise ValueError("jira.ready names no gate: no issue could ever let a pull request go")
        self.read = {}

    def issue(self, key):
        """The issue `key`, or None when Jira knows none."""
        if key not in self.read:
            fields = self.jira.issue(key)
            gate = next((g for g in self.gates if g.holds(fields)), None) if fields is not None else None
            self.read[key] = Issue(key, self.jira.browse(key), gate) if fields is not None else None
        return self.read[key]


def approved(raw):
    """Whether every reviewer approved: at least one, and nobody short of it."""
    reviewers = raw.get("reviewers") or []
    return bool(reviewers) and all(r["status"] == "APPROVED" for r in reviewers)


def named(raw, activities, rules):
    """The keys the description and every person's comment name, in order."""
    texts = [raw.get("description") or ""]
    for a in activities:
        if a["action"] == "COMMENTED" and a.get("commentAction") == "ADDED":
            texts += said(a["comment"], rules)
    return list(dict.fromkeys(k for t in texts for k in KEY.findall(t)))


def said(comment, rules):
    """The texts of a comment and its replies, but an agent's."""
    text = comment.get("text") or ""
    if not rules.agent(text):
        yield text
    for reply in comment.get("comments") or []:
        yield from said(reply, rules)


def issues(linked, raw, activities, rules, tracker):
    """The issues the pull request is for: those Bitbucket `linked`, or
    else those it names. A key Jira does not know is no issue."""
    keys = linked or named(raw, activities, rules)
    return [i for i in map(tracker.issue, keys) if i]


def blocked(found):
    """The issues that keep the pull request from merging."""
    return [i for i in found if not i.gate]
