"""Jira Server (Data Center), as the Inbox reads it: one issue at a time,
its fields by name. Nothing here writes.
"""

import json
import urllib.error
import urllib.parse
import urllib.request

API = "/rest/api/2"
# Some Jira fronts refuse Python's own User-Agent outright (403).
AGENT = "hal-inbox"


class Jira:
    def __init__(self, url, token):
        self.url = url.rstrip("/")
        self.token = token

    def issue(self, key):
        """The issue's fields by their names (`Status`, `Validation
        Strategy`) and by their ids, or None when Jira knows no such issue:
        a word that only looks like a key, or one you cannot see. Any other
        failure is raised: a token Jira refuses must not read as "no issue"."""
        url = "{}{}/issue/{}?{}".format(self.url, API, urllib.parse.quote(key), urllib.parse.urlencode({"expand": "names"}))
        request = urllib.request.Request(url, headers={"Authorization": "Bearer " + self.token, "User-Agent": AGENT})
        try:
            with urllib.request.urlopen(request, timeout=60) as response:
                found = json.loads(response.read())
        except urllib.error.HTTPError as e:
            if e.code == 404:
                return None
            raise RuntimeError("GET issue {}: {}".format(key, e.code)) from e
        except OSError as e:
            raise RuntimeError("GET issue {}: {}".format(key, e)) from e
        fields, names = found.get("fields") or {}, found.get("names") or {}
        return {**fields, **{names[i]: v for i, v in fields.items() if i in names}}

    def browse(self, key):
        return "{}/browse/{}".format(self.url, key)


def text(value):
    """A field's value as words: an option's value, a status's name, a
    list's items joined; None for an empty field."""
    if value is None:
        return None
    if isinstance(value, list):
        said = [t for t in map(text, value) if t]
        return ", ".join(said) or None
    if isinstance(value, dict):
        return next((str(value[k]) for k in ("value", "name", "key") if value.get(k) is not None), None)
    return str(value)
