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
assert args[args.index("--request") + 1] == "GET"
assert args[args.index("--write-out") + 1] == "\nDIFFZ_ENTIRE_HTTP:%{http_code}"
assert args[args.index("--dump-header") + 1] == "/dev/stderr"
assert config.startswith('header = "Authorization: Bearer ')
assert config.endswith('"\n') and config.count("\n") == 1
assert not any("Bearer" in a or "signature" in a for a in args), "credential leaked into argv"
url = urlsplit(args[args.index("--url") + 1])
scenario = (root / "scenario").read_text().strip()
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
