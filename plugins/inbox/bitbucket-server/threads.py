"""A pull request's comment threads, who wrote each word, and whose turn it is.

A thread is a root comment and every reply under it, flattened in the order
they were written. Its key is `<root>@<newest>`: a new word in it is a new
key, and so are numbered picks on its newest word (`<root>@<newest>+1,2`).

Who wrote a comment is mostly its author. But an agent may post as you, so
the settings name agents by how they sign their words (`agents`), each in
one of three roles:

- a `fixer` answers reviewers on your pull requests. When it asks, it asks
  with numbered options (`1. …` at the start of a line), and a keycap
  reaction (:one:) on its comment picks one. Anything else it says is its
  report, nothing for you to read.
- a `reviewer` posts findings. A finding is not your word even when it is
  posted as you; on someone else's pull request it waits on that author.
- `bookkeeping` is no one's word, as a service account's is not: a thread it
  opens is not a thread.

Whose turn a thread is:

- On your own pull request, an open thread is yours when someone else has
  the newest word. With a fixer, the fixer has those: yours are only its
  questions, and the threads it has are counted, not listed. A word of
  yours is meant for the fixer when the thread is yours or the fixer spoke
  in it.
- On a pull request you review, an open thread is yours when you spoke in
  it, or someone called you in it by name (`@"you"`), and someone else has
  the newest word, unless that word is a finding or a fixer's report.

Words in `strip` (a byline a tool signs every comment with) are left out
wherever a comment is shown. A reply that opens with one of the `fixed` words ("Fixed in abc…") reports a
fix: there is nothing to answer.
"""

import re

# Bitbucket's keycap emoticons, by shortcut.
NUMBERS = {"one": 1, "two": 2, "three": 3, "four": 4, "five": 5, "six": 6, "seven": 7, "eight": 8, "nine": 9}
# A numbered option: `1. …` at the start of a line.
OPTION = re.compile(r"^\s*([1-9])\.\s", re.M)
ROLES = ("fixer", "reviewer", "bookkeeping")


def words(value):
    """A setting that is one string or a list of them, as a tuple."""
    if value is None:
        return ()
    return (value,) if isinstance(value, str) else tuple(value)


class Agent:
    """An agent that writes as someone, known by how it signs its words."""

    def __init__(self, setting):
        self.name = setting.get("name", "Agent")
        self.role = setting.get("role", "fixer")
        if self.role not in ROLES:
            raise ValueError("agent {}: role is one of {}".format(self.name, ", ".join(ROLES)))
        self.opens = words(setting.get("opens"))
        self.ends = words(setting.get("ends"))
        if not self.opens and not self.ends:
            raise ValueError("agent {}: say how it signs, with opens or ends".format(self.name))
        self.tag = re.compile(setting["tag"], re.M) if setting.get("tag") else None

    def signed(self, text):
        text = text.strip()
        return ((not self.opens or text.startswith(self.opens))
                and (not self.ends or text.endswith(self.ends)))

    def unsigned(self, text):
        """The text without the signature, and the tag it carries, if any."""
        text = text.strip()
        opening = next((o for o in self.opens if text.startswith(o)), "")
        # A heading may go on after the signature's words, as
        # `#### Review by <model>` does: the whole line is the signature.
        if opening.startswith("#"):
            text = text.split("\n", 1)[1] if "\n" in text else ""
        else:
            text = text[len(opening):]
        ending = next((e for e in self.ends if text.endswith(e)), "")
        text = text[: len(text) - len(ending)].strip()
        tag = None
        if self.tag:
            found = self.tag.search(text)
            if found:
                tag = " · ".join(g for g in found.groups() if g) or found.group(0)
                text = (text[: found.start()] + text[found.end():]).strip()
        return text, tag


class Rules:
    """The settings' word on whose turn a thread is."""

    def __init__(self, settings):
        self.agents = [Agent(a) for a in settings.get("agents", [])]
        # Bylines left out wherever a comment is shown: words a tool signs
        # every comment with, whoever wrote it.
        self.strip = words(settings.get("strip"))
        self.fixed = re.compile(r"\s*({})\b".format("|".join(re.escape(w) for w in words(settings.get("fixed")))),
                                re.I) if settings.get("fixed") else None

    @property
    def fixer(self):
        """The fixer's name, or None when nobody answers reviewers for you."""
        return next((a.name for a in self.agents if a.role == "fixer"), None)

    def agent(self, text):
        return next((a for a in self.agents if a.signed(text)), None)

    def reports_a_fix(self, comment):
        return bool(self.fixed and self.fixed.match(comment["text"]))


def options(text):
    """How many numbered options a comment offers: its highest number, 0 for none."""
    return max((int(n) for n in OPTION.findall(text)), default=0)


def picks(comment):
    """The options people picked by reacting with a number, lowest first."""
    found = []
    for reaction in comment.get("properties", {}).get("reactions", []):
        number = NUMBERS.get(reaction["emoticon"]["shortcut"])
        if number:
            found += [{"number": number, "by": u["slug"], "name": u.get("displayName", u["slug"])}
                      for u in reaction["users"]]
    return sorted(found, key=lambda p: (p["number"], p["by"]))


def flattened(comment):
    yield comment
    for reply in comment.get("comments", []):
        yield from flattened(reply)


def read(c, rules):
    """One comment as the rules see it."""
    agent = rules.agent(c["text"])
    role = agent.role if agent else None
    text, tag = agent.unsigned(c["text"]) if agent else (c["text"].strip(), None)
    for byline in rules.strip:
        text = text.replace(byline, "").strip()
    return {
        "id": c["id"],
        "author": c["author"]["slug"],
        "name": c["author"].get("displayName", c["author"]["slug"]),
        "agent": agent.name if agent else None,
        "role": "bookkeeping" if c["author"].get("type") == "SERVICE" else role,
        "text": c["text"],
        "said": text,
        "tag": tag,
        "at": c["createdDate"],
        "picked": picks(c) if role == "fixer" else [],
    }


def threads(activities, rules):
    """Every comment thread in a pull request's activities, oldest first."""
    found = {}
    for activity in activities:
        if activity["action"] != "COMMENTED" or activity.get("commentAction") != "ADDED":
            continue
        root = activity["comment"]
        comments = [read(c, rules) for c in sorted(flattened(root), key=lambda c: (c["createdDate"], c["id"]))]
        newest = comments[-1]
        key = "{}@{}".format(root["id"], newest["id"])
        if newest["picked"]:
            key += "+" + ",".join(str(p["number"]) for p in newest["picked"])
        anchor = root.get("anchor") or activity.get("commentAnchor") or {}
        found[root["id"]] = {
            "id": root["id"],
            "key": key,
            "path": anchor.get("path"),
            "line": anchor.get("line"),
            "task": root.get("severity") == "BLOCKER",
            "resolved": bool(root.get("threadResolved")) or root.get("state") == "RESOLVED",
            "comments": comments,
        }
    # Replies arrive nested under their root; a thread whose root was a reply
    # elsewhere would be counted twice.
    nested = {c["id"] for t in found.values() for c in t["comments"][1:]}
    return [t for i, t in sorted(found.items()) if i not in nested]


def open_for_review(thread):
    """Whether the thread is open and about the code: not bookkeeping."""
    return (not thread["resolved"] and thread["comments"][0]["role"] != "bookkeeping"
            and thread["comments"][-1]["role"] != "bookkeeping")


def yours(comment, me):
    """Whether you wrote the comment yourself: under your name, unsigned."""
    return comment["author"] == me and comment["role"] is None


def calls(comment, me):
    """Whether the comment calls you by name: `@"me"`, or `@me` when the
    name needs no quotes."""
    return re.search(r'@(?:"{0}"|{0}(?![\w.-]))'.format(re.escape(me)), comment["text"]) is not None


def asks(comment):
    """Whether the comment is a fixer's question with no option picked yet."""
    return comment["role"] == "fixer" and options(comment["text"]) > 0 and not comment["picked"]


def turn_on_my_own(thread, me, rules):
    """Whose turn an open thread on my own pull request is: "me", "fixer"
    or None for nobody I wait on. My fixer posts as me; another's fixer
    is a reviewer's voice like any other."""
    def my_fixers(comment):
        return comment["role"] == "fixer" and comment["author"] == me

    newest = thread["comments"][-1]
    if my_fixers(newest):
        if newest["picked"]:
            return "fixer"
        return "me" if asks(newest) else None
    if yours(newest, me):
        root = thread["comments"][0]
        spoke = any(my_fixers(c) for c in thread["comments"])
        return "fixer" if rules.fixer and (yours(root, me) or spoke) else None
    if rules.fixer:
        return "fixer"
    return None if rules.reports_a_fix(newest) else "me"


def turn_as_reviewer(thread, me, rules):
    """Whether an open thread on a pull request I review waits on me."""
    newest = thread["comments"][-1]
    if newest["author"] == me or not any(c["author"] == me or calls(c, me) for c in thread["comments"]):
        return False
    if newest["role"] == "reviewer" or rules.reports_a_fix(newest):
        return False
    return newest["role"] != "fixer" or asks(newest)
