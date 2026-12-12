#!/usr/bin/env python3
"""Push after serving the old diff, optionally also serving its file listing."""
import json
from pathlib import Path
import sys
import time

root = Path(__file__).parent
pr = 'repos/demo/art/pulls/7'
route = sys.argv[-1].split('?')[0]
raw = 'Accept: application/vnd.github.diff' in sys.argv
listing = route == pr + '/files'
metadata = route == pr and not raw
both = (root / 'push-after-files').exists()
diff_sampled = root / 'diff-sampled'
files_sampled = root / 'files-sampled'


def pushed():
    return diff_sampled.exists() and (not both or files_sampled.exists())


def record(sample, head):
    with sample.open('a') as log:
        log.write(head[0])


def reply(value):
    body = value if isinstance(value, str) else json.dumps(value)
    sys.stdout.write('HTTP/2 200\r\n\r\n' + body)
    sys.exit(0)


if route == 'user':
    reply(dict(login='demo'))

# A concurrent metadata read sees the push. A leading metadata read has
# no peers to wait for, so it returns the original head at the deadline.
if not raw and not (listing and both):
    deadline = time.monotonic() + (0.5 if metadata else 5)
    while not pushed() and time.monotonic() < deadline:
        time.sleep(0.005)

current = pushed()
head = ('c' if current else 'b') * 40
line = 3 if current else 2
original = '@@ -1,3 +1,3 @@\n fn total() -> u32 {\n-    0\n+    price()'
moved = '@@ -1,3 +1,4 @@\n fn total() -> u32 {\n-    0\n+    audit();\n+    price()'
hunk = (moved if current else original) + '\n }'

if raw or listing:
    record(diff_sampled if raw else files_sampled, head)
    if raw:
        reply('diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n' + hunk + '\n')
    reply([dict(filename='a.rs', status='modified', changes=line, additions=line-1, deletions=1, patch=hunk)])
if metadata:
    record(root / 'heads', head)
    reply(dict(title='Calculate totals', state='open', changed_files=1,
               base=dict(sha='a'*40, repo=dict(id=1, name='art', owner=dict(login='demo'))),
               head=dict(sha=head)))
if route == pr + '/comments':
    reply([dict(id=11, user=dict(login='River'), body='Does this include tax?', path='a.rs',
                side='RIGHT', line=line, original_line=2, commit_id=head,
                original_commit_id='b'*40, diff_hunk=original)])
if '/compare/' in route:
    reply(dict(merge_base_commit=dict(sha='a'*40)))
if route.endswith('/check-runs'):
    reply(dict(check_runs=[]))
if route.endswith('/status'):
    reply(dict(statuses=[]))
if route.endswith('/actions/runs'):
    reply(dict(workflow_runs=[]))
reply([])
