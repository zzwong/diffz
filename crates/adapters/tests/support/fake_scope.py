#!/usr/bin/env python3
"""Serve merge-base comparisons from a disposable repository, never the network."""
import json
from pathlib import Path
import subprocess
import sys

root = Path(__file__).parent
repo = root / 'repo'


def git(*args, data=b''):
    return subprocess.check_output(['git', *args], cwd=repo, input=data).decode().rstrip('\n')


def setup(fmt):
    repo.mkdir()
    git('init', '-q', '--object-format=' + fmt)
    git('config', 'user.name', 'Demo')
    git('config', 'user.email', 'demo@example.com')
    ids = {}

    def commit(label, parents, link=None, other=None, executable=None, **files):
        tree = []
        for name, body in sorted({'seed': b'first\n', **files}.items()):
            blob = git('hash-object', '-w', '--stdin', data=body)
            mode = '100755' if name == executable else '100644'
            tree.append(f'{mode} blob {blob}\t{name}\n')
        for path, target in [('sub', link), ('other', other)]:
            if target:
                tree.append(f'160000 commit {ids[target]}\t{path}\n')
        if label == 'Odd':
            path = b'prefix-' + b'x' * 172 + b'\t\n\\\xff'
            entry = f'160000 commit {ids["C"]}\t'.encode() + path + b'\0'
            tree = git('mktree', '-z', data=''.join(tree).replace('\n', '\0').encode() + entry)
        else:
            tree = git('mktree', data=''.join(tree).encode())
        edges = [arg for parent in parents for arg in ('-p', ids[parent])]
        ids[label] = git('commit-tree', tree, '-m', label, *edges)
        git('update-ref', 'refs/heads/' + label, ids[label])

    b = dict(already=b'one\n')
    c = dict(**b, later=b'two\n')
    d = dict(**c, last=b'three\n')
    commit('A', '')
    commit('B', 'A', **b)
    commit('C', 'B', **c)
    commit('D', 'C', **d)
    commit('X', 'A', side=b'side\n')
    commit('R', 'X', side=b'side\n', rewrite=b'rewritten\n')
    commit('M', 'DX', **d, side=b'side\n')
    commit('E', 'D', **d)
    commit('F', 'E', moved=d['last'], picture=b'\0abc', empty=b'', **b)
    commit('G', 'A', changed=b'old', removed=b'gone\r\n')
    commit('H', 'G', changed=b'new\r\nnext\n', added=b'first\r\nlast', executable='seed')
    commit('J', 'A', link='B', **b)
    commit('K', 'J', link='C', **c)
    commit('L', 'K', link='D', **c)
    commit('N', 'L', **c)
    commit('V', 'N', link='C', **c)
    commit('W', 'V', sub=c['later'], **b)
    commit('P', 'J', link='C', other='C', **c)
    commit('T', 'B', **c, **{'.gitattributes': b'later diff\n'})
    commit('U', 'T', **c, **{'.gitattributes': b'later -diff\n'})
    if 'branches' in sys.argv:
        for n in range(50):
            commit('Sibling' + str(n), 'J', link='B', **c)
    if 'renames' in sys.argv:
        commit('Odd', 'J', link='C', **b)
        commit('Both', 'J', link='B', other='C', **b)
        commit('Masked', ['Both'], other='B', **b)
        commit('Still', 'J', link='B', **c)
        commit('Moved', ['Still'], other='B', **c)
        commit('Reverted', 'K', link='B', **b)
        for name, body in [('Latin', b'caf\xe9\n'), ('Long', b'x' * 1048577 + b'\n')]:
            commit(name, 'A', old=body)
            commit(name + 'Prior', [name], old=body, **b)
            commit(name + 'Moved', [name + 'Prior'], new=body, **b)
    git('symbolic-ref', 'HEAD', 'refs/heads/D')
    (root / 'ids').write_text(json.dumps(ids))
    (root / 'reviews').write_text('[]')
    (root / 'head').write_text('B')
    (root / 'fault').write_text('')


if sys.argv[1] == 'setup':
    setup(sys.argv[2])
    sys.exit()

ids = json.loads((root / 'ids').read_text())
head = ids[(root / 'head').read_text()]
fault = (root / 'fault').read_text()
reviews = json.loads((root / 'reviews').read_text())
method = sys.argv[sys.argv.index('--method') + 1]
endpoint = next(a for a in sys.argv if a == 'user' or a.startswith('repos/')).split('?')[0]
diff = 'Accept: application/vnd.github.diff' in sys.argv
with (root / 'calls').open('a') as calls:
    print(method, endpoint, 'diff' if diff else 'json', file=calls)


def send(body, status=200):
    page = fault.startswith('tail page') and endpoint.endswith(ids['A'] + '...' + ids['C'])
    link = 'Link: <next>; rel="next"\r\n' if page else ''
    print(f'HTTP/2 {status} OK\r\n{link}\r', flush=True)
    sys.stdout.write(body if isinstance(body, str) else json.dumps(body))
    sys.exit()


def node(oid):
    tree, *parents = git('show', '-s', '--format=%T %P', oid).split()
    return dict(sha=oid, parents=[dict(sha=p) for p in parents],
                commit=dict(tree=dict(sha=tree), message=git('show', '-s', '--format=%s', oid)))


def comparison(left, right):
    base = git('merge-base', left, right)
    raw = git('diff', '--full-index', '-M', base, right, '--')
    if left == ids['A'] and right == ids['C'] and fault in ('drop first', 'drop later'):
        first = (root / 'calls').read_text().count(endpoint) == 1
        if first == (fault == 'drop first'):
            raw = raw.split('\ndiff --git a/later')[0]
    if left == ids['B'] and right == ids['C']:
        if fault.endswith('false empty') and diff: send('')
        if fault == 'wrong mode':
            raw = raw.replace('new file mode 100644', 'new file mode 100755').replace('\n--- /dev/null', ' 100644\n--- /dev/null')
        if fault == 'wrong addition': raw = raw.replace('+two', '+other')
        if fault == 'early eof':
            raw = raw.replace('+two', '+two\n\\ No newline at end of file\n+three').replace('+1 @@', '+1,2 @@')
    if left == ids['J'] and right == ids['K']:
        if fault == 'old gitlink': raw = raw.replace('-Subproject commit ' + ids['B'], '-Subproject commit ' + ids['X'])
        if fault == 'new gitlink': raw = raw.replace('+Subproject commit ' + ids['C'], '+Subproject commit ' + ids['X'])
    if left == ids['G'] and right == ids['H']:
        if fault == 'wrong deletion': raw = raw.replace('-gone', '-other')
        if fault == 'early new eof': raw = raw.replace('+new\r\n', '+new\r\n\\ No newline at end of file\n')
    if diff:
        if fault == '406':
            send({}, 406)
        if fault == 'broken':
            send(raw.rsplit('\n', 1)[0] + '\n')
        send(raw + '\n' if raw else '')
    files = []
    for block in raw.split('diff --git ')[1:]:
        old, new = [p[2:] for p in block.splitlines()[0].split()]
        status = ('renamed' if old != new else 'added' if '\nnew file mode' in block else
                  'removed' if '\ndeleted file mode' in block else 'modified')
        blob = git('rev-parse', f'{base if status == "removed" else right}:{new}')
        row = dict(filename=new, status=status, sha=blob, additions=0, deletions=0)
        if old != new:
            row['previous_filename'] = old
        if '\n@@' in block:
            row['patch'] = block[block.index('\n@@') + 1:].rstrip('\n')
            lines = row['patch'].splitlines()
            row['additions'] = sum(s.startswith('+') for s in lines)
            row['deletions'] = sum(s.startswith('-') for s in lines)
        row['changes'] = row['additions'] + row['deletions']
        files.append(row)
    if endpoint.endswith('/files'):
        send(files)
    nodes = [node(oid) for oid in git('rev-list', '--reverse', '--topo-order', left + '..' + right).split()]
    behind = int(git('rev-list', '--count', right + '..' + left))
    status = ('identical' if left == right else 'ahead' if base == left else
              'behind' if base == right else 'diverged')
    meta = dict(base_commit=node(left), merge_base_commit=node(base), commits=nodes,
                total_commits=len(nodes), ahead_by=len(nodes), behind_by=behind, status=status, files=files)
    if left == ids['A'] and fault == 'partial':
        meta['total_commits'] += 1
    if left == ids['A'] and fault == 'absent':
        del meta['commits']
    if left == ids['A'] and fault.startswith('tail'):
        meta['commits'] = nodes[-1:]
        if fault == 'tail reversed parents':
            nodes[-1]['parents'].reverse()
        if fault == 'tail parents only':
            del nodes[-1]['commit']['tree']
            nodes[-1]['parents'] = [dict(sha=ids['X'])]
        if fault == 'tail tree only':
            del nodes[-1]['parents']
            nodes[-1]['commit']['tree'] = node(left)['commit']['tree']
    if left == ids['E'] and right == ids['F'] and fault == 'rename':
        del next(row for row in files if row['status'] == 'renamed')['previous_filename']
    if left == ids['B'] and right == ids['C']:
        if fault.endswith('false empty'):
            nodes[-1]['commit']['tree'] = node(left)['commit']['tree']
            files.clear()
        if fault == 'head tree':
            meta['head_commit'] = node(right)
            meta['head_commit']['commit']['tree'] = node(left)['commit']['tree']
        if fault == 'head parents':
            meta['head_commit'] = node(right)
            meta['head_commit']['parents'] = [dict(sha=ids['X'])]
        if fault == 'base parents':
            for key in ('base_commit', 'merge_base_commit'):
                meta[key]['parents'] = [dict(sha=ids['X'])]
        if fault == 'base tree':
            for key in ('base_commit', 'merge_base_commit'):
                meta[key]['commit']['tree'] = node(ids['X'])['commit']['tree']
        if fault == 'identity moved': (root / 'fault').write_text('id')
        if fault == 'missing parent': nodes[-1]['parents'] = []
        if fault == 'duplicate': nodes += nodes
        if fault == 'wrong parent': nodes[-1]['parents'][0]['sha'] = ids['X']
        if fault == 'tree': nodes[-1]['commit']['tree'] = meta['base_commit']['commit']['tree']
        if fault == 'blob': files[0]['sha'] = ids['D']
        if fault == 'size': send(' ' * (8 * 1024 * 1024) + json.dumps(meta))
        if fault == 'inaccessible': send({}, 404)
        if fault == 'block':
            import time
            (root / 'waiting').touch()
            time.sleep(30)
        if fault == 'wrong head': nodes[-1]['sha'] = ids['D']
        if fault == 'wrong base': meta['base_commit'] = node(ids['A'])
        if fault == 'wrong merge': meta['merge_base_commit'] = node(ids['A'])
        if fault == 'zero': nodes.clear()
        if fault == 'path': files[0]['filename'] = 'other'
        if fault == 'status': files[0]['status'] = 'removed'
        if fault == 'count': files[0]['changes'] = 0
        if fault == 'missing text': del files[0]['patch']
        if fault == 'text': files[0]['patch'] = files[0]['patch'].replace('two', 'bad')
        if fault == 'cap': files *= 300
        if fault == 'exit':
            print('HTTP/2 200 OK\n\n' + json.dumps(meta))
            sys.exit(1)
    send(meta)


pr = 'repos/demo/delta/pulls/7'
if endpoint == 'user':
    send(dict(login='other' if fault == 'account' else 'demo'))
if endpoint == pr and not diff:
    if fault == 'reassigned': (root / 'fault').write_text('id')
    send(dict(number=8 if fault == 'number' else 7, title='Change', changed_files=len(git('diff', '--name-only', ids['A'], head).splitlines()),
              state='closed' if fault == 'closed' else 'open', head=dict(sha=head),
              base=dict(sha=ids['A'], repo=dict(owner=dict(login='demo'), name='other' if fault == 'route' else 'delta', id=88 if fault == 'id' else 77))))
if endpoint == pr or endpoint == pr + '/files':
    comparison(ids['A'], head)
if '/compare/' in endpoint:
    comparison(*endpoint.split('/')[-1].split('...'))
if endpoint == pr + '/reviews':
    if method == 'POST':
        p = json.load(sys.stdin)
        if fault == 'reject': send({}, 422)
        r = dict(id=101 + len(reviews), user=dict(login='demo'), state={'APPROVE': 'APPROVED', 'COMMENT': 'COMMENTED', 'REQUEST_CHANGES': 'CHANGES_REQUESTED'}[p['event']], body=p.get('body', ''), commit_id=p['commit_id'])
        reviews.append(r)
        (root / 'reviews').write_text(json.dumps(reviews))
        (root / 'comments').write_text(json.dumps(p['comments']))
        if fault == 'lost': send({}, 502)
        if fault == 'moved after post': (root / 'fault').write_text('id')
        if fault == 'unverified': r['commit_id'] = ids['X']
        send(r, 201)
    if fault == 'id':
        send([dict(id=444, user=dict(login='demo'), state='APPROVED', body='review', commit_id=ids['B'])])
    send(reviews)
if endpoint.endswith('/comments') and '/reviews/' in endpoint and (root / 'comments').exists():
    send(json.loads((root / 'comments').read_text()))
if endpoint.endswith('check-runs'): send(dict(check_runs=[]))
if endpoint.endswith('/runs'): send(dict(workflow_runs=[]))
if endpoint.endswith('/status'): send(dict(statuses=[]))
send([])
