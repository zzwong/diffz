#!/usr/bin/env python3
"""An invented fork PR with a merge base behind the target tip."""
import json
from pathlib import Path
import sys
import time

root = Path(__file__).parent
args = sys.argv[1:]
endpoint = args[-1]
route = endpoint.split('?')[0]
pr = 'repos/demo/art/pulls/7'
files = [
    dict(filename='scene.png', status='modified', changes=0),
    dict(filename='light/été #1.png', previous_filename='dark/100%?.png', status='renamed', changes=0),
    dict(filename='new.jpg', status='added', changes=0),
    dict(filename='gone.png', status='removed', changes=0),
    dict(filename='omitted.png', status='modified', changes=12),
    dict(filename='pointer.png', status='added', changes=1,
         patch='@@ -0,0 +1 @@\n+version https://git-lfs.github.com/spec/v1'),
    dict(filename='link.png', status='added', changes=1, patch='@@ -0,0 +1 @@\n+scene.png'),
]


def reply(value, code=200):
    body = value if isinstance(value, bytes) else json.dumps(value).encode()
    sys.stdout.buffer.write(f'HTTP/2 {code}\r\n\r\n'.encode() + body)
    sys.exit(int(code >= 400))


if '/contents/' in route:
    with (root / 'calls').open('a') as log:
        print(json.dumps(args), file=log)
    mode = (root / 'mode').read_text()
    if mode == 'wait':
        time.sleep(20)
    if mode == 'overflow':
        reply(b'x' * 100000)
    if mode == 'html':
        print('HTTP/2 200\nContent-type: text/html; charset=utf-8\n\nimage-payload-marker')
        sys.exit(0)
    if mode == 'lf':
        sys.stdout.buffer.write(b'HTTP/2 200\n\n\x89PNG\r\n\r\nimage-payload-marker')
        sys.exit(0)
    if mode == 'empty':
        reply(b'')
    if mode == 'malformed':
        print('image-payload-marker', file=sys.stderr)
        print('image-payload-marker')
        sys.exit(1)
    reply(b'\x89PNG\r\n\x1a\n\0image-payload-marker', int(mode))
if route == 'user':
    reply(dict(login='demo'))
if route == pr:
    if 'Accept: application/vnd.github.diff' in args:
        reply({}, 406)
    reply(dict(title='Landscapes', state='open', changed_files=len(files),
               base=dict(sha='a' * 40, repo=dict(id=1, name='art', owner=dict(login='demo'))),
               head=dict(sha='c' * 40, repo=dict(id=2, name='art', owner=dict(login='fork')))))
if route == pr + '/files':
    reply(files)
if '/compare/' in route:
    reply(dict(merge_base_commit=dict(sha='b' * 40)))
if route.endswith('/check-runs'):
    reply(dict(check_runs=[]))
if route.endswith('/status'):
    reply(dict(statuses=[]))
if route.endswith('/actions/runs'):
    reply(dict(workflow_runs=[]))
reply([])
