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


case = (root / 'case').read_text() if (root / 'case').exists() else ''
diff = None
empty = 'e69de29bb2d1d6434b8b29ae775ad8c2e48c5391'
empty256 = '473a0f4c3be8a93681a267e3b1e9a7dcda1185436fe141f7749120a303721813'
if case == 'incomplete':
    files = [dict(filename=f'{status}.png', status=status, changes=0)
             for status in ('renamed', 'copied')]
elif case == 'empty-moves':
    files = [dict(filename='renamed.png', status='renamed', changes=0, sha=empty),
             dict(filename='copied.png', status='copied', changes=0, sha=empty256),
             dict(filename='prefix.png', status='renamed', changes=0, sha=empty[:7]),
             dict(filename='unsupported.png', status='copied', changes=0, sha=empty+'00'),
             dict(filename='unknown.png', status='renamed', changes=0)]
elif case in ('empty', 'truncated'):
    status = 'modified' if case == 'truncated' else 'added'
    files = [dict(filename='empty.png', status=status, changes=0, additions=0, deletions=0,
                  sha=empty)]
elif case == 'indexed':
    head = 'd' * 40
    files = []
    diff = b''
    for name, old, new, listing, mode in [
        ('grown', empty, head, head, '100644'),
        ('shrunk', 'a' * 64, empty256, None, '100755'),
        ('prefix', empty[:7], empty256[:7], empty256[:7], '100644'),
        ('mismatch', empty, head, 'a' * 40, '100644'),
        ('link', empty, head, head, '120000'),
        ('module', empty, head, head, '160000'),
        ('added', empty, head, head, '100644'),
        ('deleted', head, empty, head, '100644'),
    ]:
        status = {'added': 'added', 'deleted': 'removed'}.get(name, 'modified')
        files.append(dict(filename=name+'.png', status=status, changes=0, sha=listing))
        header = {'added': 'new file mode 100644\n', 'deleted': 'deleted file mode 100644\n'}.get(name, '')
        diff += (f'diff --git a/{name}.png b/{name}.png\n{header}'
                 f'index {old}..{new} {mode}\nBinary files differ\n').encode()
elif case == 'unified':
    files = [dict(filename='scene.png', status='modified', changes=0),
             dict(filename='other.png', status='modified', changes=0),
             dict(filename='new.png', previous_filename='wrong.png', status='renamed', changes=0),
             dict(filename='added.png', status='added', changes=0),
             dict(filename='twice.png', status='modified', changes=0),
             dict(filename='twice.png', status='modified', changes=0),
             dict(filename='stale.png', status='modified', changes=0, sha='d' * 40)]
    diff = b''.join(f'diff --git a/{n}.png b/{n}.png\nBinary files differ\n'.encode()
                    for n in ('scene', 'unlisted', 'added', 'twice'))
    diff += b'diff --git a/old.png b/new.png\nrename from old.png\nrename to new.png\nBinary files differ\n'
    diff += b'diff --git a/stale.png b/stale.png\nindex 1234567..2345678 100644\nBinary files differ\n'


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
    if mode.startswith('mime:'):
        mime = mode[5:]
        body = b'{"name":"scene.png","size":5908,"type":"file"}'
        if mime in ('image/png', 'application/octet-stream', 'application/vnd.github.raw+json',
                    'Application/Problem+JSON'):
            body = b'\x89PNG\r\n\x1a\n'
        sys.stdout.buffer.write(f'HTTP/2 200\r\nContent-Type: {mime}\r\n\r\n'.encode() + body)
        sys.exit(0)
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
        if diff is not None:
            reply(diff)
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
