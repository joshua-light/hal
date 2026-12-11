"""The Bitbucket Server source's rules, on made-up pull request activity.

    python3 -m unittest discover -s plugins/inbox/bitbucket-server
"""

import json
import os
import subprocess
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import merges  # noqa: E402
import source  # noqa: E402
import threads  # noqa: E402

ME, BOB = "me", "bob"
FIX = {"name": "Claude", "role": "fixer", "opens": "#### Automated Fix", "ends": "_by Claude_"}
REVIEW = {"name": "Automated review", "role": "reviewer", "opens": "#### Review by ",
          "tag": r"^\*\*\[(\w+)\]\*\*\s*(?:\(confidence:\s*(\d+)\))?\s*$"}
REPORT = {"role": "bookkeeping", "opens": "#### Review report"}


def fixed_by_claude(text):
    return "#### Automated Fix\n\n" + text + "\n\n_by Claude_"


class Pr:
    """A pull request's activity, written one comment at a time."""

    def __init__(self):
        self.roots, self.ids, self.at = [], {}, 0

    def say(self, who, text, under=None, reactions=None, path="src/a.py", line=3, **root):
        self.at += 1
        c = {"id": 100 + self.at, "author": {"slug": who, "displayName": who.title()},
             "text": text, "createdDate": self.at * 1000, "comments": []}
        if reactions:
            c["properties"] = {"reactions": [{"emoticon": {"shortcut": e}, "users": [{"slug": u}]}
                                             for e, u in reactions]}
        if under is None:
            c.update(root)
            self.roots.append(({"action": "COMMENTED", "commentAction": "ADDED", "comment": c,
                                "commentAnchor": {"path": path, "line": line}}))
        else:
            self.ids[under]["comments"].append(c)
        self.ids[c["id"]] = c
        return c["id"]

    def threads(self, rules):
        return threads.threads(self.roots, rules)


def rules(*agents, **more):
    return threads.Rules({"agents": list(agents), **more})


MINE = {"project": "P", "repo": "repo", "number": 7, "title": "Fix it",
        "url": "https://bb/projects/P/repos/repo/pull-requests/7/overview", "author": ME}


class Settings:
    def __init__(self, r, explain=None):
        self.rules, self.explain = r, explain


def thread_key(pr, root, settings):
    return next(t["key"] for t in pr.threads(settings.rules) if t["id"] == root)


class OnMyOwn(unittest.TestCase):
    def turn(self, pr, r):
        [thread] = pr.threads(r)
        return threads.turn_on_my_own(thread, ME, r)

    def test_without_a_fixer_a_reviewers_word_is_mine(self):
        pr = Pr()
        pr.say(BOB, "Why 3?")
        self.assertEqual(self.turn(pr, rules()), "me")

    def test_with_a_fixer_a_reviewers_word_is_the_fixers(self):
        pr = Pr()
        pr.say(BOB, "Why 3?")
        self.assertEqual(self.turn(pr, rules(FIX)), "fixer")

    def test_the_fixers_question_is_mine_until_a_number_picks_an_option(self):
        pr = Pr()
        root = pr.say(BOB, "Why 3?")
        pr.say(ME, fixed_by_claude("Which?\n\n1. Keep 3\n2. Use 4"), under=root)
        self.assertEqual(self.turn(pr, rules(FIX)), "me")

        pr = Pr()
        root = pr.say(BOB, "Why 3?")
        asked = pr.say(ME, fixed_by_claude("Which?\n\n1. Keep 3\n2. Use 4"), under=root,
                       reactions=[("two", ME)])
        [thread] = pr.threads(rules(FIX))
        self.assertEqual(thread["key"], "{}@{}+2".format(root, asked))
        self.assertEqual(threads.turn_on_my_own(thread, ME, rules(FIX)), "fixer")

    def test_the_fixers_report_waits_on_nobody(self):
        pr = Pr()
        root = pr.say(BOB, "Why 3?")
        pr.say(ME, fixed_by_claude("Fixed in abc."), under=root)
        self.assertIsNone(self.turn(pr, rules(FIX)))

    def test_my_word_goes_to_the_fixer_only_in_my_thread_or_one_it_spoke_in(self):
        pr = Pr()
        root = pr.say(BOB, "Why 3?")
        pr.say(ME, "I will look.", under=root)
        self.assertIsNone(self.turn(pr, rules(FIX)))

        pr = Pr()
        pr.say(ME, "Rename this.")
        self.assertEqual(self.turn(pr, rules(FIX)), "fixer")

    def test_a_reply_that_reports_a_fix_asks_nothing(self):
        pr = Pr()
        root = pr.say(ME, "Rename this.")
        pr.say(BOB, "Done in abc", under=root)
        self.assertIsNone(self.turn(pr, rules(fixed=["Fixed", "Done in"])))
        self.assertEqual(self.turn(pr, rules()), "me")


class AsReviewer(unittest.TestCase):
    def waits(self, pr, r=None):
        r = r or rules(FIX, REVIEW)
        [thread] = pr.threads(r)
        return threads.turn_as_reviewer(thread, ME, r)

    def test_a_thread_i_spoke_in_waits_when_someone_else_has_the_newest_word(self):
        pr = Pr()
        root = pr.say(ME, "Why 3?")
        self.assertFalse(self.waits(pr))
        pr.say(BOB, "Because.", under=root)
        self.assertTrue(self.waits(pr))

    def test_a_thread_i_never_spoke_in_is_not_mine(self):
        pr = Pr()
        pr.say(BOB, "Note to self.")
        self.assertFalse(self.waits(pr))

    def test_a_thread_that_calls_me_by_name_waits_until_i_answer(self):
        pr = Pr()
        root = pr.say(BOB, '@"me" I moved the rules to the README.')
        self.assertTrue(self.waits(pr))
        pr.say(ME, "Thanks.", under=root)
        self.assertFalse(self.waits(pr))

        pr = Pr()
        pr.say(BOB, "@me look here.")
        self.assertTrue(self.waits(pr))

        pr = Pr()
        pr.say(BOB, '@"meg" and @mean, look here.')
        self.assertFalse(self.waits(pr))

    def test_an_answer_to_my_automated_finding_is_mine_but_the_authors_fixer_report_is_not(self):
        pr = Pr()
        root = pr.say(ME, "#### Review by Opus\n\n**[Minor]** (confidence: 80)\n\nOff by one.")
        pr.say(BOB, "Not a bug.", under=root)
        self.assertTrue(self.waits(pr))

        pr = Pr()
        root = pr.say(ME, "#### Review by Opus\n\n**[Minor]**\n\nOff by one.")
        pr.say(BOB, fixed_by_claude("Fixed in abc."), under=root)
        self.assertFalse(self.waits(pr))
        pr = Pr()
        root = pr.say(ME, "#### Review by Opus\n\n**[Minor]**\n\nOff by one.")
        pr.say(BOB, fixed_by_claude("Which?\n\n1. Keep\n2. Fix"), under=root)
        self.assertTrue(self.waits(pr))


class Comments(unittest.TestCase):
    def test_a_finding_is_shown_without_its_heading_and_with_its_tag(self):
        pr = Pr()
        pr.say(ME, "#### Review by Opus 5\n\n**[Minor]** (confidence: 80)\n\nOff by one.")
        [thread] = pr.threads(rules(REVIEW))
        shown = source.comment(thread["comments"][0], ME)
        self.assertEqual((shown["who"], shown["mine"], shown["agent"], shown["tag"], shown["text"]),
                         ("Automated review", False, True, "Minor · 80", "Off by one."))

    def test_a_byline_is_left_out_of_every_comment(self):
        pr = Pr()
        pr.say(BOB, "Why 3?\n\n_ai byline_")
        [thread] = pr.threads(rules(strip=["_ai byline_"]))
        self.assertEqual(thread["comments"][0]["said"], "Why 3?")

    def test_a_bookkeeping_thread_is_no_thread(self):
        pr = Pr()
        pr.say(ME, "#### Review report\n\n3 findings")
        [thread] = pr.threads(rules(REPORT))
        self.assertFalse(threads.open_for_review(thread))

    def test_an_agent_must_say_how_it_signs(self):
        with self.assertRaises(ValueError):
            rules({"name": "Claude"})


class Group(unittest.TestCase):
    def test_my_pull_request_lists_the_fixers_question_and_counts_the_rest(self):
        pr = Pr()
        pr.say(BOB, "Why 3?")
        root = pr.say(BOB, "Why 4?", line=9)
        pr.say(ME, fixed_by_claude("Which?\n\n1. Keep 4\n2. Use 5"), under=root)
        settings = Settings(rules(FIX))
        group = source.group(pr.roots, MINE, ME, settings)
        [item] = group["items"]
        self.assertEqual((item["kind"], item["picks"], item["who"], item["title"], item["where"]),
                         ("question", 2, "Claude", "Why 4?", "a.py:9"))
        self.assertEqual(item["key"], "P/repo/7/{}".format(thread_key(pr, root, settings)))
        self.assertEqual(group["note"], "1 with Claude")


class Review:
    """A pull request I review, written one event at a time."""

    def __init__(self, status="UNAPPROVED"):
        self.status, self.activities, self.at, self.head = status, [], 0, "h0"

    def event(self, action, who, **more):
        self.at += 1
        self.activities.insert(0, {"action": action, "user": {"slug": who, "displayName": who.title()},
                                   "createdDate": self.at * 1000, **more})

    def push(self, *commits, removed=0, who=BOB):
        """Commits as (id, subject) or (id, subject, parents)."""
        head, self.head = self.head, commits[0][0] if commits else self.head
        self.event("RESCOPED", who, fromHash=self.head, previousFromHash=head, added={
            "commits": [{"id": c[0], "displayId": c[0], "message": c[1] + "\n\nBody.",
                         "parents": [{}] * (c[2] if len(c) > 2 else 1)} for c in commits],
            "total": len(commits)}, removed={"total": removed})

    def raw(self):
        return {"id": 7, "title": "Fix it", "author": {"user": {"slug": BOB}},
                "toRef": {"displayId": "main", "repository": {"slug": "repo", "project": {"key": "P"}}},
                "fromRef": {"displayId": "fix", "latestCommit": self.head},
                "links": {"self": [{"href": "https://bb/pr/7"}]}, "updatedDate": self.at * 1000,
                "reviewers": [{"user": {"slug": ME}, "status": self.status}]}

    def item(self, r=None):
        files = {"c1": ["src/a.py"], "c2": ["src/{}.py".format(n) for n in range(12)]}
        groups = source.to_review([self.raw()], ME, {("P", "repo", 7): self.activities},
                                  Settings(r or rules()), lambda project, repo, commit: files[commit])
        return groups[0]["items"][0] if groups else None


class Pushes(unittest.TestCase):
    def test_an_approval_hides_the_pull_request_until_someone_pushes_after_it(self):
        pr = Review("APPROVED")
        pr.push(("c1", "First"))
        pr.event("APPROVED", ME)
        self.assertIsNone(pr.item())

        pr.event("RESCOPED", BOB, fromHash="c1", previousFromHash="c1")  # only main moved
        self.assertIsNone(pr.item())

        pr.push(("c2", "Second"))
        item = pr.item()
        self.assertEqual((item["where"], item["color"]), ("approved · 1 new commit", "green"))
        self.assertIn("### 1 push since your approval", item["body"])
        self.assertIn("- `c2` Second\n  - `src/0.py`", item["body"])
        self.assertIn("  - _and 2 more_", item["body"])
        self.assertNotIn("First", item["body"])

    def test_the_news_starts_after_my_last_word_but_not_after_an_agents_under_my_name(self):
        pr = Review("NEEDS_WORK")
        pr.push(("c1", "First"))
        pr.event("REVIEWED", ME)
        pr.push(("c2", "Second"))
        pr.event("COMMENTED", ME, comment={"text": "#### Review by Opus\n\nOff by one."})
        item = pr.item(rules(REVIEW))
        self.assertEqual((item["where"], item["color"]), ("needs work · 1 new commit", "yellow"))
        self.assertIn("since your review", item["body"])
        self.assertIn("Second", item["body"])

    def test_without_my_word_the_page_shows_the_newest_push_alone(self):
        pr = Review()
        pr.push(("c1", "First"))
        pr.push(("m1", "Merge main", 2), ("c2", "Second"), removed=3)
        item = pr.item()
        self.assertEqual((item["where"], item["color"]), ("not reviewed", "white"))
        self.assertIn("### Latest push", item["body"])
        self.assertIn("**Bob** rewrote the branch: 2 commits in place of 3", item["body"])
        self.assertIn("- `m1` Merge main _(merge)_\n- `c2` Second", item["body"])
        self.assertNotIn("First", item["body"])


class Jira:
    """Issues by key, as fields by name; a key it lacks is unknown to Jira."""

    def __init__(self, **issues):
        self.issues = issues

    def issue(self, key):
        return self.issues.get(key.replace("-", "_"))

    def browse(self, key):
        return "https://jira/browse/" + key


class Bitbucket:
    def __init__(self, linked=(), check=None):
        self.linked, self.check = list(linked), check or {"canMerge": True, "vetoes": []}

    def issues(self, project, repo, number):
        return self.linked

    def merge(self, project, repo, number):
        return self.check


READY = [{"field": "Validation Strategy", "value": "Developer Validation Only"},
         {"field": "Status", "value": "Ready for merge"}]


class Mine:
    """A pull request of mine, every reviewer's word on it set."""

    def __init__(self, *statuses, description="", draft=False):
        self.statuses, self.description, self.draft, self.activities = statuses, description, draft, []

    def raw(self):
        return {"id": 7, "title": "Fix it", "author": {"user": {"slug": ME}}, "draft": self.draft,
                "description": self.description,
                "toRef": {"displayId": "main", "repository": {"slug": "repo", "project": {"key": "P"}}},
                "fromRef": {"displayId": "fix", "latestCommit": "h1"},
                "links": {"self": [{"href": "https://bb/pr/7"}]}, "updatedDate": 1000,
                "reviewers": [{"user": {"slug": "r{}".format(n)}, "status": s} for n, s in enumerate(self.statuses)]}

    def item(self, bitbucket=None, r=None, **issues):
        settings = Settings(r or rules())
        settings.bitbucket = bitbucket or Bitbucket()
        settings.tracker = merges.Tracker({"url": "https://jira", "token": "t", "ready": READY})
        settings.tracker.jira = Jira(**issues)
        groups = source.to_merge([self.raw()], {("P", "repo", 7): self.activities}, settings)
        return groups[0]["items"][0] if groups else None


def fields(status, strategy="Full QA Testing 🟢"):
    return {"Status": {"name": status}, "Validation Strategy": {"value": strategy}}


class Merge(unittest.TestCase):
    def test_every_reviewer_must_approve(self):
        self.assertIsNone(Mine().item())
        self.assertIsNone(Mine("APPROVED", "NEEDS_WORK").item())
        self.assertIsNone(Mine("APPROVED", draft=True).item())
        item = Mine("APPROVED", "APPROVED").item()
        self.assertEqual((item["kind"], item["where"], item["key"]), ("merge", "no issue", "merge/P/repo/7@h1"))

    def test_an_issue_lets_it_go_by_its_validation_strategy_or_its_status(self):
        pr = Mine("APPROVED")
        linked = Bitbucket(["ABC-1"])
        self.assertIsNone(pr.item(linked, ABC_1=fields("In Review")))
        item = pr.item(linked, ABC_1=fields("In Review", "Developer Validation Only 🔴"))
        self.assertEqual(item["where"], "ABC-1 Developer Validation Only")
        self.assertIn("[ABC-1](https://jira/browse/ABC-1): Validation Strategy: Developer Validation Only",
                      item["body"])
        self.assertEqual(pr.item(linked, ABC_1=fields("Ready for Merge"))["where"], "ABC-1 Ready for merge")

    def test_every_issue_must_let_it_go(self):
        pr = Mine("APPROVED")
        two = Bitbucket(["ABC-1", "ABC-2"])
        self.assertIsNone(pr.item(two, ABC_1=fields("Ready for merge"), ABC_2=fields("Open")))

    def test_without_a_linked_issue_the_description_and_a_persons_comment_name_it(self):
        pr = Mine("APPROVED", description="Part of ABC-1, see UTF-8.")
        self.assertIsNone(pr.item(ABC_1=fields("Open")))
        self.assertEqual(pr.item(ABC_1=fields("Ready for merge"))["where"], "ABC-1 Ready for merge")

        pr = Mine("APPROVED")
        thread = Pr()
        root = thread.say(BOB, "#### Review by Opus\n\nSee `feature/ABC-2-other`.")
        thread.say(BOB, "This is ABC-1.", under=root)
        pr.activities = thread.roots
        self.assertIsNone(pr.item(r=rules(REVIEW), ABC_1=fields("Open"), ABC_2=fields("Open")))
        self.assertEqual(pr.item(r=rules(REVIEW), ABC_1=fields("Ready for merge"), ABC_2=fields("Open"))["where"],
                         "ABC-1 Ready for merge")

    def test_a_linked_issue_outranks_a_named_one(self):
        pr = Mine("APPROVED", description="Follows ABC-2.")
        item = pr.item(Bitbucket(["ABC-1"]), ABC_1=fields("Ready for merge"), ABC_2=fields("Open"))
        self.assertEqual(item["where"], "ABC-1 Ready for merge")

    def test_bitbucket_says_what_blocks_the_merge_itself(self):
        check = {"canMerge": False, "vetoes": [{"summaryMessage": "Requires all tasks to be resolved"}]}
        item = Mine("APPROVED").item(Bitbucket(check=check))
        self.assertEqual(item["where"], "no issue · checks block it")
        self.assertIn("Bitbucket: Requires all tasks to be resolved", item["body"])
        self.assertEqual(Mine("APPROVED").item(Bitbucket(check={"conflicted": True}))["where"], "no issue · conflicted")

    def test_a_tracker_without_a_gate_is_refused(self):
        with self.assertRaises(ValueError):
            merges.Tracker({"url": "https://jira", "token": "t"})


class Run(unittest.TestCase):
    def test_without_a_url_and_token_it_says_what_to_set(self):
        done = subprocess.run([sys.executable, str(HERE / "source.py"), "list"], capture_output=True,
                              text=True, env={**os.environ, "HAL_INBOX_SETTINGS": json.dumps({"url": "x"})})
        self.assertEqual(done.returncode, 1)
        self.assertIn("set token", done.stderr)


if __name__ == "__main__":
    unittest.main()
