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


class Run(unittest.TestCase):
    def test_without_a_url_and_token_it_says_what_to_set(self):
        done = subprocess.run([sys.executable, str(HERE / "source.py"), "list"], capture_output=True,
                              text=True, env={**os.environ, "HAL_INBOX_SETTINGS": json.dumps({"url": "x"})})
        self.assertEqual(done.returncode, 1)
        self.assertIn("set token", done.stderr)


if __name__ == "__main__":
    unittest.main()
