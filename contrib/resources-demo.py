#!/usr/bin/env python3
"""Write fake broker data for the Resources tab into a throwaway directory.

    python3 contrib/resources-demo.py [DIR]      # default: target/resources-demo

Then run hal with the two variables it prints. Nothing under ~/.hal is read
or written. Times are relative to now, so rerun it to refresh the demo.
"""
import json
import random
import sys
import time
from pathlib import Path

H = 3600
DAY = 24 * H

REGISTRY = '''\
[hosts.main]
[hosts.wh]
ssh = "workhorse"

[resources.android]
host = "wh"
description = "Android phone, for installing and running a client build"
[resources.main-tps]
host = "main"
description = "TPS checkout + Unity Editor on this machine"
[resources.wh-tps]
host = "wh"
description = "TPS checkout + Unity Editor on the workhorse"
[resources.gpu]
host = "wh"
description = "RTX 4090 for local model runs"
[resources.ios]
host = "main"
description = "iPhone, for TestFlight builds"

[accounts.cc-1]
provider = "claude"
home_mode = "default"
[accounts.cc-2]
provider = "claude"
home_mode = "default"
[accounts.codex-1]
provider = "codex"
home = "~/.codex"
'''

# Each profile is one way of using a resource, chosen so every insight shows:
# a tidy skill, an idle one, one that never releases, contention, a guest.
#   (resource, kind, role, skill, who, holds/day, hold hours, idle share, exit share)
PROFILES = [
    ('android', 'tps', 'verification', None, 'worker', 4, (1.0, 3.0), 0.55, 0.6),
    ('android', 'tps', 'implementation', 'device-test', 'worker', 3, (0.2, 0.6), 0.05, 0.0),
    ('android', None, None, None, 'guest', 0.5, (0.3, 1.0), None, 0.3),
    ('main-tps', 'tps', 'implementation', 'unity-build', 'worker', 2, (2.0, 6.0), 0.1, 0.05),
    ('main-tps', 'tps', 'review', None, 'worker', 1, (0.5, 1.5), 0.4, 0.5),
    ('wh-tps', 'tps', 'implementation', 'unity-build', 'worker', 0.7, (1.0, 3.0), 0.15, 0.0),
    ('gpu', 'ml', 'eval', 'run-evals', 'worker', 6, (1.5, 3.5), 0.05, 0.0),
]


def holder_fields(profile, n):
    res, kind, role, skill, who, *_ = profile
    holder = f'tk-{n}' if who == 'worker' else 'josh-manual'
    return {'holder': holder, 'who': who, 'kind': kind, 'role': role, 'skill': skill}


def history(now, rng):
    """30 days of ended holds and withdrawn waits, served FIFO per resource."""
    arrivals = []
    for profile in PROFILES:
        per_day, t = profile[5], now - 30 * DAY
        while (t := t + rng.expovariate(per_day / DAY)) < now - 2 * H:
            arrivals.append((t, profile))
    arrivals.sort(key=lambda a: a[0])
    lines, busy_until = [], {}
    for n, (t, profile) in enumerate(arrivals, 100):
        res, *_, (lo, hi), idle_share, exit_share = profile
        fields = holder_fields(profile, n)
        waited = max(0.0, busy_until.get(res, 0) - t)
        if waited > 1800 and rng.random() < 0.3:
            lines.append({'type': 'wait', 'resource': res, **fields, 'start': t,
                          'end': t + 1800, 'ended': 'withdrawn'})
            continue
        start = t + waited
        length = rng.uniform(lo, hi) * H
        if start + length > now - H:
            continue
        busy_until[res] = start + length
        idle = None if idle_share is None else length * idle_share * rng.uniform(0.6, 1.3)
        lines.append({'type': 'hold', 'resource': res, **fields, 'start': start, 'end': start + length,
                      'waited': waited, 'ended': 'exit' if rng.random() < exit_share else 'release',
                      'idle': idle, 'tools': rng.randint(5, 80)})
    lines.sort(key=lambda line: line['end'])
    return lines


def holdings(now):
    """Right now: android held with two in the queue, main-tps held by a guest."""
    worker = {'who': 'worker', 'kind': 'tps'}
    return {
        'holds': {
            'android': {'session': 'w7', 'holder': 'tk-7', **worker, 'role': 'verification', 'skill': None,
                        'start': now - 0.7 * H, 'waited': 300,
                        'activity': {'last': now - 900, 'idle': 600, 'tools': 12,
                                     'in_tool': False, 'ends_seen': True}},
            'main-tps': {'session': 'guest-4242', 'holder': 'josh-manual', 'who': 'guest', 'kind': None,
                         'role': None, 'skill': None, 'start': now - 25 * 60, 'waited': 0},
        },
        'waits': {
            'w8 android': {'session': 'w8', 'holder': 'tk-8', **worker, 'role': 'implementation',
                           'skill': 'device-test', 'resource': 'android', 'start': now - 20 * 60},
            'w9 android': {'session': 'w9', 'holder': 'tk-9', **worker, 'role': 'verification',
                           'skill': None, 'resource': 'android', 'start': now - 4 * 60},
        },
    }


USAGE = {
    'cc-1': {'health': 'ready', 'windows': [{'name': 'five_hour', 'used': 63.0},
                                            {'name': 'seven_day', 'used': 41.0}]},
    'cc-2': {'health': 'ready', 'windows': [{'name': 'five_hour', 'used': 92.0},
                                            {'name': 'seven_day', 'used': 78.0}]},
    'codex-1': {'health': 'login_required', 'windows': []},
}


def main():
    root = Path(__file__).resolve().parent.parent
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else root / 'target' / 'resources-demo'
    out.mkdir(parents=True, exist_ok=True)
    now = time.time()
    rng = random.Random(7)
    (out / 'resources.toml').write_text(REGISTRY)
    (out / 'ledger.jsonl').write_text(''.join(json.dumps(line) + '\n' for line in history(now, rng)))
    (out / 'holdings.json').write_text(json.dumps(holdings(now)))
    (out / 'usage.json').write_text(json.dumps(USAGE))
    print(f'HAL_RESOURCE_CONFIG={out}/resources.toml HAL_RESOURCE_DIR={out} cargo run -p hal')


if __name__ == '__main__':
    main()
