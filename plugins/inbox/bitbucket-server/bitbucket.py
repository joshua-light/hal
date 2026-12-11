"""Bitbucket Server (Data Center), as the Inbox reads and writes it.

The writes are a comment's resolution and a reaction on a comment: picking an
option and resolving a thread. Nothing else here writes.
"""

import json
import urllib.error
import urllib.parse
import urllib.request

API = "/rest/api/latest"
# Reactions live in their own plugin's REST space, not the core API's.
LIKES = "/rest/comment-likes/latest"
# So do the Jira issues a pull request is linked to.
ISSUES = "/rest/jira/latest"


class BitbucketError(RuntimeError):
    """A failed request; `status` is the HTTP code, None when no answer came."""

    def __init__(self, message, status=None):
        super().__init__(message)
        self.status = status


class Bitbucket:
    def __init__(self, url, token):
        self.url = url.rstrip("/")
        self.token = token

    def request(self, method, path, body=None, space=API, **query):
        return json.loads(self.send(method, path, body, space, **query)[0] or b"{}")

    def send(self, method, path, body=None, space=API, **query):
        """The raw answer: its body and its headers."""
        url = self.url + space + path
        if query:
            url += "?" + urllib.parse.urlencode(query)
        headers = {"Authorization": "Bearer " + self.token}
        data = None
        if body is not None:
            headers["Content-Type"] = "application/json"
            data = json.dumps(body).encode()
        request = urllib.request.Request(url, data=data, headers=headers, method=method)
        try:
            with urllib.request.urlopen(request, timeout=60) as response:
                return response.read(), response.headers
        except urllib.error.HTTPError as e:
            try:
                errors = json.loads(e.read() or b"{}").get("errors") or [{}]
            except ValueError:
                errors = [{}]
            raise BitbucketError("{} {}: {} {}".format(method, path, e.code, errors[0].get("message", "")),
                                 status=e.code) from e
        except OSError as e:
            raise BitbucketError("{} {}: {}".format(method, path, e)) from e

    def pages(self, path, **query):
        """Every value of a paged resource."""
        start = 0
        while True:
            page = self.request("GET", path, start=start, limit=100, **query)
            yield from page["values"]
            if page.get("isLastPage", True):
                return
            start = page["nextPageStart"]

    def me(self):
        """The token owner's user slug."""
        _, headers = self.send("GET", "/application-properties")
        slug = headers.get("X-AUSERNAME")
        if not slug:
            raise BitbucketError("the token names no user: is it a personal access token?")
        return slug

    def dashboard(self, role):
        """Every open pull request where I have `role`: AUTHOR or REVIEWER."""
        return list(self.pages("/dashboard/pull-requests", role=role, state="OPEN"))

    def pull_request(self, project, repo, number):
        return self.request("GET", self.path(project, repo, number))

    def changes(self, project, repo, number):
        """The paths the pull request changes."""
        found = self.request("GET", self.path(project, repo, number) + "/changes", limit=200)
        return [c["path"]["toString"] for c in found.get("values", [])]

    def commit_changes(self, project, repo, commit):
        """The paths a commit changes, against its first parent."""
        path = "/projects/{}/repos/{}/commits/{}/changes".format(project, repo, commit)
        return [c["path"]["toString"] for c in self.pages(path)]

    def activities(self, project, repo, number):
        """The pull request's activity, newest first; comment threads among it."""
        return list(self.pages(self.path(project, repo, number) + "/activities"))

    def issues(self, project, repo, number):
        """The Jira keys Bitbucket links the pull request to, from its title,
        branch and commits; none when the server has no Jira linked."""
        try:
            found = self.request("GET", self.path(project, repo, number) + "/issues", space=ISSUES)
        except BitbucketError as e:
            if e.status == 404:
                return []
            raise
        return [i["key"] for i in found] if isinstance(found, list) else []

    def merge(self, project, repo, number):
        """Whether Bitbucket would merge the pull request now: `canMerge`,
        `conflicted`, and the `vetoes` of its merge checks."""
        return self.request("GET", self.path(project, repo, number) + "/merge")

    def comment(self, project, repo, number, comment):
        return self.request("GET", "{}/comments/{}".format(self.path(project, repo, number), comment))

    def transition(self, project, repo, number, comment, **fields):
        """Set `state` or `threadResolved` on a comment, at its current
        version. Bitbucket refuses any change to a resolved thread, so one
        is returned untouched: someone closed it already."""
        current = self.comment(project, repo, number, comment)
        if current.get("threadResolved"):
            return current
        path = "{}/comments/{}".format(self.path(project, repo, number), comment)
        return self.request("PUT", path, {"version": current["version"], **fields})

    def react(self, project, repo, number, comment, emoticon):
        """Put my `emoticon` (a shortcut: `one`, `eyes`) on a comment."""
        path = "{}/comments/{}/reactions/{}".format(self.path(project, repo, number), comment, emoticon)
        self.request("PUT", path, space=LIKES)

    @staticmethod
    def path(project, repo, number):
        return "/projects/{}/repos/{}/pull-requests/{}".format(project, repo, number)
