#!/usr/bin/env python3
"""Asserts the byte-preserving curl boundary without making any request."""
import json
from pathlib import Path
import sys
import time
from urllib.parse import urlsplit, parse_qs, unquote

root = Path(__file__).resolve().parent
args = sys.argv[1:]
config = sys.stdin.read()
assert args[0] == "--disable", "curlrc was not disabled first"
assert "--location" not in args and "-L" not in args, "redirects were enabled"
assert args[args.index("--max-redirs") + 1] == "0"
assert args[args.index("--proto") + 1] == "=https"
assert args[args.index("--config") + 1] == "-"
method = args[args.index("--request") + 1]
assert args[args.index("--write-out") + 1] == "\nDIFFZ_ENTIRE_HTTP:%{http_code}"
assert args[args.index("--dump-header") + 1] == "/dev/stderr"
assert config.startswith('header = "Authorization: Bearer ')
assert config.endswith('"\n')
assert not any("Bearer" in a or "signature" in a for a in args), "credential leaked into argv"
url = urlsplit(args[args.index("--url") + 1])
scenario = (root / "scenario").read_text().strip()
BODY_TEXT = "BODY TEXT MUST NOT APPEAR"


def nth(label):
    path = root / (label + ".count")
    n = int(path.read_text()) + 1 if path.exists() else 1
    path.write_text(str(n))
    return n


def reply(body, status=200, headers=None):
    # --dump-header /dev/stderr: headers on stderr, so stdout holds only the body.
    sys.stderr.write("HTTP/2 " + str(status) + "\r\n")
    for name, value in (headers or {}).items():
        sys.stderr.write(name + ": " + value + "\r\n")
    sys.stderr.write("\r\n")
    sys.stdout.buffer.write(body + b"\nDIFFZ_ENTIRE_HTTP:" + str(status).encode())
    sys.exit(0)


def problem(status, kind=None, headers=None):
    body = {"title": BODY_TEXT, "detail": BODY_TEXT, "status": status}
    if kind:
        body["type"] = "https://entire.com/errors/git-read/" + kind
    reply(json.dumps(body).encode(), status, headers)


if method == "POST":
    import sqlite3

    assert scenario.startswith("write-")
    assert url.scheme == "https" and url.netloc == "aws-eu-west-1.api.entire.io"
    assert "--retry" not in args and not url.query
    repo = "01JBBBBBBBBBBBBBBBBBBBBBBB"
    prefix = f"/api/v1/repos/{repo}/changes/7/"
    route = url.path.removeprefix(prefix)
    step = {"reviews": "start", "reviews/rev_1/comments": "publish", "approvals": "approve"}[route]
    lines = config.splitlines()
    assert lines[1] == 'header = "Content-Type: application/json"'
    key = None
    if step != "approve":
        assert len(lines) == 4
        key = json.loads(lines[2].removeprefix("header = ")).removeprefix("Idempotency-Key: ")
        assert key
    else:
        assert len(lines) == 3
    raw = json.loads(lines[-1].removeprefix("data-binary = "))
    body = json.loads(raw)
    assert "actor_id" not in raw
    with (root / "posts").open("a") as out:
        out.write(json.dumps(dict(step=step, body=body, key=key)) + "\n")
    # Observe the durable state at the transport boundary.
    db = sqlite3.connect(f"file:{root}/state/review.sqlite3?mode=ro", uri=True)
    entry, = db.execute("SELECT data FROM outbox WHERE state='in_flight'").fetchall()
    saved = json.loads(entry[0])
    if step == "approve":
        assert saved["baseline_review_ids"] == ["previous"]
        assert saved["phase"]["Approval"]["request"]["payload"] == raw
        assert body["event"] == "approve"
        approval = dict(id="new", event="approved", commit_sha="b"*40, body=body.get("body"))
        if scenario == "write-legacy-event":
            approval["event"] = "approve"
        if scenario == "write-wrong-event":
            approval["event"] = "dismissed"
        if scenario == "write-body-different":
            approval["body"] = "A different message"
        if scenario == "write-body-absent":
            del approval["body"]
        if scenario == "write-body-malformed":
            approval["body"] = False
        result = dict(ok=True, approval=approval)
        if scenario in ("write-approve-409", "write-code-only", "write-type-only", "write-disabled"):
            code = "conflict" if scenario == "write-disabled" else "approval_head_mismatch"
            error = dict(status=409, title=BODY_TEXT, detail="Approvals gate is disabled" if code == "conflict" else BODY_TEXT)
            if scenario != "write-type-only":
                error["code"] = code
            if scenario != "write-code-only":
                error["type"] = "https://entire.com/errors/" + code
            reply(json.dumps(error).encode(), 409, {"Content-Type": "application/problem+json"})
        if scenario == "write-malformed-conflict":
            reply(BODY_TEXT.encode(), 409)
    else:
        phase = saved["phase"]["Review"]
        assert phase["requests"][step + "_payload"] == raw
        assert phase["requests"][step + "_idempotency_key"] == key
        if step == "start":
            assert phase["started"] is None
            assert body == dict(base_sha="c"*40, head_sha="b"*40)
            result = dict(body, review_id="rev_1", code_version_id="v1", repo_id=repo,
                          trail_id="01JEEEEEEEEEEEEEEEEEEEEEEE", limits=dict(max_comments_per_batch=100))
            if scenario.startswith("write-null-base-"):
                result["base_sha"] = None
                if scenario == "write-null-base-bad-start-head":
                    result["head_sha"] = "wrong"
            if scenario == "write-missing-base":
                del result["base_sha"]
            if scenario.startswith("write-bad-"):
                field = scenario.removeprefix("write-bad-")
                result[field] = "" if field in ("review_id", "code_version_id") else "wrong"
            if scenario == "write-limit":
                result["limits"]["max_comments_per_batch"] = 1
        else:
            assert phase["started"] == dict(review_id="rev_1", code_version_id="v1", max_comments_per_batch=100)
            assert all(c["severity"] == "low" for c in body["comments"])
            results = [dict(client_id=c["client_id"], status="existing" if i else "created")
                       for i, c in enumerate(body["comments"])]
            if scenario == "write-error":
                results[-1]["error"] = "invalid"
            if scenario == "write-conflict":
                results[-1]["client_id"] = results[0]["client_id"]
            if scenario == "write-missing":
                results.pop()
            result = dict(results=results)
    if scenario.startswith("write-" + step + "-"):
        code = scenario.split("-")[-1]
        if code == "lost":
            sys.exit(52)
        if code == "timeout":
            sys.exit(28)  # CURLE_OPERATION_TIMEDOUT after sending the request
        problem(int(code), headers={"Retry-After": "1"})
    reply(json.dumps(result).encode(), 201 if step == "start" else 200)

assert method == "GET" and config.count("\n") == 1
if scenario == "captured":
    fixtures = root / "fixtures"
    repo = json.loads((fixtures / "repos.json").read_bytes())["repos"][0]
    assert url.scheme == "https" and url.netloc == "aws-us-east-2.api.entire.io"
    assert url.path == "/api/v1/git/repos/" + repo["primaries"]["processing"] + "/raw/config.json"
    assert parse_qs(url.query) == {"ref": [json.loads((fixtures / "change_open.json").read_bytes())["head_sha"]]}
else:
    assert url.scheme == "https" and url.netloc == "aws-eu-west-1.api.entire.io"
    assert url.path.startswith("/api/v1/git/repos/01JBBBBBBBBBBBBBBBBBBBBBBB/raw/")
    assert parse_qs(url.query) in ({"ref": ["b" * 40]}, {"ref": ["c" * 40]})
with (root / "curl-calls.jsonl").open("a") as out:
    out.write(json.dumps({"args": args, "header_in_stdin": True}) + "\n")

if scenario == "captured":
    reply((fixtures / "raw_config.json").read_bytes())
count = nth("curl")
if scenario == "source-sleep":
    (root / "curl-sleeping").write_text("ready")
    time.sleep(30)
if scenario == "source-redirect":
    reply(b"redirect", 302, {"Location": "https://evil.example/"})
if scenario == "source-404":
    reply(b"{\"title\":\"Not Found\"}", 404)
if scenario == "source-missing-file":
    reply(b"", 404, {"Entire-Path": unquote(url.path).rsplit("/raw/", 1)[1], "Entire-Size": "0"})
if scenario == "source-ref-not-found":
    problem(404, "ref-not-found")
if scenario == "source-lag" or (scenario == "source-lag-once" and count == 1):
    problem(404, "object-missing")
if scenario == "source-429":
    problem(429, headers={"Retry-After": "1"})
if scenario == "source-too-large":
    reply(b"a" * (32 * 1024 * 1024 + 1))
if scenario == "source-declared-too-large":
    # curl's exit code when Content-Length passes --max-filesize.
    sys.exit(63)
if scenario == "source-crlf":
    reply(b"first\r\nsecond\r\nno final newline")
if scenario == "source-binary":
    reply(bytes(range(256)) + b"\x00\xff\r\n")
if unquote(url.path).endswith("/odd name?#.json"):
    reply(b'{"exact":"special path"}')
reply(b'{"value":2,"nested":{"x":3}}')
