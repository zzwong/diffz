#!/usr/bin/env python3
"""Recorded-shape Entire v0.12.2 CLI boundary; no network and no credentials.

The JSON shapes follow the published Entire Core/regional OpenAPI. Scenario
files live beside this executable so tests need no shared process environment.
"""
import base64
import json
import os
from pathlib import Path
import re
import sys
import time
from urllib.parse import parse_qs, urlsplit

ROOT = Path(__file__).resolve().parent
scenario_path = ROOT / "scenario"
SCENARIO = scenario_path.read_text().strip() if scenario_path.exists() else "normal"
REPO = "01JBBBBBBBBBBBBBBBBBBBBBBB"
CHANGE_PATH = "/api/v1/repos/" + REPO + "/changes/7"
PROJECT = "01JCCCCCCCCCCCCCCCCCCCCCCC"
TRAIL = "01JDDDDDDDDDDDDDDDDDDDDDDD"
CHANGE = "01JEEEEEEEEEEEEEEEEEEEEEEE"
DECOY = "01JFFFFFFFFFFFFFFFFFFFFFFF"
GROUP = "repo_01JGGGGGGGGGGGGGGGGGGGGGGG"
BASE, HEAD, MERGE = "a" * 40, "b" * 40, "c" * 40
MOVED = "d" * 40
API = "https://aws-eu-west-1.api.entire.io"
PROJECT_API = "https://aws-us-east-2.api.entire.io"
FORGE = "gh" if SCENARIO.startswith("gh-") else "et"
PROVIDER = "github" if FORGE == "gh" else "entire"
ROUTING_SCENARIO = SCENARIO[3:] if SCENARIO.startswith("gh-") else SCENARIO


def token(audience="https://us.auth.entire.io", subject="account_1"):
    def enc(value):
        return base64.urlsafe_b64encode(json.dumps(value).encode()).decode().rstrip("=")

    return enc({"alg": "none"}) + "." + enc({"aud": audience, "sub": subject}) + ".signature"


def record(args):
    # Deliberately never record token values; the test can still prove pinning.
    with (ROOT / "calls.jsonl").open("a") as out:
        out.write(json.dumps({
            "args": args,
            "api_origin": os.environ.get("ENTIRE_API_BASE_URL"),
            "has_token": bool(os.environ.get("ENTIRE_TOKEN")),
            "web_override": os.environ.get("ENTIRE_WEB_BASE_URL"),
        }) + "\n")


def die(message):
    print(message, file=sys.stderr)
    sys.exit(90)


def response(value, status=200, headers=None):
    # CLI 0.13.7 --include: status line and headers on stderr, body on stdout.
    if SCENARIO != "missing-status":
        print("HTTP/1.1 " + str(status) + " fixture", file=sys.stderr)
        for name, header in (headers or {}).items():
            print(name + ": " + header, file=sys.stderr)
    if value is None:
        pass
    elif isinstance(value, bytes):
        sys.stdout.buffer.write(value)
    else:
        # Actual entire api reformats JSON; raw files must never use this path.
        print(json.dumps(value, indent=2))
    sys.exit(0 if status == 200 else 1)


def nth(label):
    path = ROOT / (label + ".count")
    n = int(path.read_text()) + 1 if path.exists() else 1
    path.write_text(str(n))
    return n


# Problem bodies carry text that must never reach a user-facing message.
BODY_TEXT = "BODY TEXT MUST NOT APPEAR"


def problem(status, kind=None, headers=None):
    body = {"title": BODY_TEXT, "detail": BODY_TEXT, "status": status}
    if kind:
        body["type"] = kind if kind.startswith("https://") else "https://entire.com/errors/git-read/" + kind
    response(body, status, headers)


args = sys.argv[1:]
record(args)
if args == ["auth", "token"]:
    count = nth("login")
    if SCENARIO == "login-sleep":
        (ROOT / "login-sleeping").write_text("ready")
        time.sleep(30)
    if SCENARIO == "bad-token":
        print("secret\"\nurl = https://evil.example/")
    elif SCENARIO == "foreign-token":
        print(token("https://evil.example"))
    elif SCENARIO == "core-audience":
        print(token("https://core.eu.entire.io"))
    elif SCENARIO == "nested-core-audience":
        print(token("https://core.eu.unknown.entire.io"))
    else:
        print(token(subject="account_2" if SCENARIO == "account-switch" and count > 1 else "account_1"))
    sys.exit(0)

# Be explicit about the whole invocation rather than accepting arbitrary flags
# that could introduce a write or route around the origin checks.
if len(args) != 7 or args[:2] != ["api", "--to"] or args[3:6] != ["--include", "--method", "GET"]:
    die("unexpected Entire invocation")

backend = args[2]
parsed = urlsplit(args[-1])
path, query = parsed.path, parse_qs(parsed.query)
if parsed.scheme or parsed.netloc or not path.startswith("/api/v1/"):
    die("endpoint is not fixed origin-relative API")
if not os.environ.get("ENTIRE_TOKEN"):
    die("operation did not pin its login")
if backend == "core":
    if os.environ.get("ENTIRE_API_BASE_URL") is not None:
        die("core read inherited data routing override")
elif backend == "cell":
    expected = PROJECT_API if path.startswith("/api/v1/" + FORGE + "/acme/trails/") else API
    if os.environ.get("ENTIRE_API_BASE_URL") != expected:
        die("request went to home cell instead of authoritative primary")
else:
    die("unexpected backend")

if path.startswith("/api/v1/repos/") and path.split("/")[5:6] == ["trails"]:
    response({"detail": "deprecated repository Trail route"}, status=410)

if SCENARIO == "unauthorized":
    response({"detail": "untrusted token " + os.environ["ENTIRE_TOKEN"]}, status=401)

if path == "/api/v1/me":
    claims = os.environ["ENTIRE_TOKEN"].split(".")[1]
    claims += "=" * (-len(claims) % 4)
    sub = json.loads(base64.urlsafe_b64decode(claims))["sub"]
    response({"global": {"accountId": sub}, "mode": "global"})

if path == "/api/v1/repos":
    if query != {"filter": [FORGE + "/acme/widget"]}:
        die("repository lookup did not preserve forge namespace")
    count = nth("directory")
    origin = "https://aws-eu-west-1.api.entire.io.evil.example" if SCENARIO == "foreign-placement" else API
    placements = [
        {"id": DECOY, "status": "ready", "apiBaseUrl": PROJECT_API},
        {"id": REPO, "status": "ready", "apiBaseUrl": origin},
    ]
    if SCENARIO == "primary-missing":
        placements.pop()
    if SCENARIO == "primary-not-ready":
        placements[-1]["status"] = "processing"
    if ROUTING_SCENARIO.startswith("catalog"):
        placements[-1].update(clusterSlug="eu-slug", cell="aws-eu-west-1")
        if ROUTING_SCENARIO == "catalog-invalid-inline":
            placements[-1]["apiBaseUrl"] = "https://aws-eu-west-1.api.entire.io.evil.example"
        elif ROUTING_SCENARIO == "catalog-null-inline":
            placements[-1]["apiBaseUrl"] = None
        else:
            del placements[-1]["apiBaseUrl"]
        if ROUTING_SCENARIO.startswith("catalog-inline-to-catalog") and count == 1:
            placements[-1]["apiBaseUrl"] = API
        if ROUTING_SCENARIO.startswith("catalog-to-inline") and count > 1:
            placements[-1]["apiBaseUrl"] = PROJECT_API if ROUTING_SCENARIO.endswith("-switch") else API
        if ROUTING_SCENARIO == "catalog-cell":
            placements[-1]["clusterSlug"] = "not-in-catalog"
        if ROUTING_SCENARIO == "catalog-empty-slug":
            placements[-1]["clusterSlug"] = ""
        if ROUTING_SCENARIO == "catalog-empty-cell":
            placements[-1]["cell"] = ""
        if ROUTING_SCENARIO == "catalog-slug-cell-conflict":
            placements[-1]["cell"] = "aws-us-east-2"
        if ROUTING_SCENARIO == "catalog-reordered":
            placements.reverse()
    row = {"id": GROUP, "full_name": "acme/widget", "provider": PROVIDER,
           "primaries": {"processing": REPO}, "placements": placements}
    if SCENARIO in ("qualified-directory", "gh-qualified", "gh-conflict"):
        row["full_name"] = FORGE + "/acme/widget"
        del row["provider"]
    if SCENARIO == "gh-conflict":
        row["provider"] = "entire"
    if SCENARIO == "gh-unqualified-missing-provider":
        del row["provider"]
    if SCENARIO == "gh-mismatched-qualified":
        row["full_name"] = "et/acme/widget"
    if SCENARIO == "repository-switch" and count > 1:
        row["id"] = "repo_01JHHHHHHHHHHHHHHHHHHHHHHH"
    directory = {"repos": [
        {"id": "repo_decoy", "full_name": "acme/widget", "provider": "entire" if FORGE == "gh" else "github",
         "primaries": {"processing": DECOY}, "placements": placements}, row,
    ], "truncated": SCENARIO == "directory-truncated",
        "candidatesIncomplete": SCENARIO == "directory-incomplete"}
    if SCENARIO == "directory-next-page":
        directory["nextPageToken"] = "next-page"
    response(directory)

if path == "/api/v1/clusters":
    if backend != "core" or query or not ROUTING_SCENARIO.startswith("catalog"):
        die("unexpected cluster catalog request")
    count = nth("catalog")
    if ROUTING_SCENARIO == "catalog-denied":
        response({"detail": "do not expose untrusted catalog errors"}, 403)
    if ROUTING_SCENARIO == "catalog-wait":
        (ROOT / "catalog-waiting").write_text("ready")
        time.sleep(2)
    if ROUTING_SCENARIO == "catalog-bytes":
        response(b" " * (1024 * 1024) + b'{"clusters":[]}')
    if ROUTING_SCENARIO == "catalog-malformed":
        response({"clusters": "not an array"})
    clusters = [
        {"slug": "us-slug", "jurisdiction": "us", "isDefault": True,
         "apiUrl": PROJECT_API, "publicUrl": "https://aws-us-east-2.entire.io"},
        {"slug": "eu-slug", "jurisdiction": "eu", "isDefault": False,
         "apiUrl": API, "publicUrl": "https://aws-eu-west-1.entire.io"},
    ]
    if ROUTING_SCENARIO == "catalog-missing":
        clusters.pop()
    elif ROUTING_SCENARIO == "catalog-ambiguous":
        clusters.append(dict(clusters[-1]))
    elif ROUTING_SCENARIO == "catalog-normalized-ambiguous":
        clusters.append(dict(clusters[-1], slug=" EU-SLUG "))
    elif ROUTING_SCENARIO == "catalog-missing-api":
        del clusters[-1]["apiUrl"]
    elif ROUTING_SCENARIO == "catalog-invalid-origin":
        clusters[-1]["apiUrl"] = "https://aws-eu-west-1.api.entire.io.evil.example"
    elif ROUTING_SCENARIO == "catalog-switch" and count > 1:
        clusters[-1]["apiUrl"] = PROJECT_API
    elif ROUTING_SCENARIO == "catalog-inline-to-catalog-switch":
        clusters[-1]["apiUrl"] = PROJECT_API
    elif ROUTING_SCENARIO == "catalog-too-many":
        clusters.extend(dict(clusters[0], slug="extra-" + str(i)) for i in range(1023))
    elif ROUTING_SCENARIO == "catalog-reordered":
        clusters.reverse()
    response({"clusters": clusters})

if path == "/api/v1/project-resolver/" + FORGE + "/acme":
    if backend != "core" or query:
        die("unexpected project resolver request")
    if SCENARIO == "repo-only":
        response({"detail": "project resolve is unavailable to this repository reader"}, status=403)
    response({"reference": {"host": FORGE, "project": "acme"},
              "project": {"id": PROJECT, "apiUrl": PROJECT_API,
                          "primaryProcessingCell": "us-cell", "region": "us"}})

if path == "/api/v1/" + FORGE + "/acme/trails/42":
    if query != {"project_id": [PROJECT], "intent_document": ["true"]}:
        die("project identity was not bound")
    if SCENARIO == "trail-denied":
        response({"detail": "project Trail is not readable"}, status=403)
    change = {"id": CHANGE, "repositoryId": REPO, "repository": "widget", "number": 7,
              "branch": "feature/work", "base": "main", "status": "open"}
    count = nth("project-detail")
    if SCENARIO == "choice-replaced" and count > 1:
        change["id"] = "different_change"
    if SCENARIO == "choice-placement-switch" and count > 1:
        change["repositoryId"] = DECOY
    changes = [] if SCENARIO == "choice-removed" and count > 1 else [change]
    if SCENARIO == "choice-final-duplicate" and count > 2:
        changes.append(dict(change, repository="other", number=9))
    if SCENARIO == "multiple":
        changes.append(dict(change, id="01JKKKKKKKKKKKKKKKKKKKKKKK", repository="other", number=9))
    trail = {"id": TRAIL, "projectId": PROJECT, "number": 42, "title": "Project intent",
             "body": "Intent", "intent": "Intent",
             "intentDocument": {"text_snapshot": "Ship the widget\n\n- keep JSON byte-exact"},
             "changes": changes}
    if SCENARIO == "trail-other-id":
        trail["id"] = DECOY
    if SCENARIO == "choice-project-switch" and count > 1:
        trail["id"] = DECOY
    if SCENARIO != "omitted-partial-flag":
        trail["isPossiblyPartial"] = SCENARIO == "partial"
    if SCENARIO == "malformed-partial-flag":
        trail["isPossiblyPartial"] = "false"
    response(trail)

def discussion_summary(i):
    return {"id": "discussion_" + str(i), "trail_id": DECOY if SCENARIO == "discussion-cross" else CHANGE,
            "title": "Discussion " + str(i), "kind": "general" if i == 1 else "review_comment",
            "resolved": i == 2, "message_count": 1, "created_at": "2026-11-08T00:00:00Z",
            "updated_at": "2026-11-08T00:01:00Z", "etag": "summary-etag",
            "last_message_at": "2026-11-08T00:01:00Z", "last_message_author": "agent",
            "participants": [{"login": "alice", "identity": {"kind": "user"}, "actor_account_id": "account_1"}], "created_by": "alice", "created_by_identity": {"kind": "user"},
            "resolved_by": None, "resolved_by_identity": None, "resolved_at": None,
            "review_comment_id": None if i == 1 else "finding_2", "review_comment": None if i == 1 else {"code_version_id": "version_old", "location": {"path": "old.txt", "line": 9}}}

if path == CHANGE_PATH + "/discussions":
    if SCENARIO == "discussion-denied": response({"detail": "denied"}, 403)
    assert query.get("per_page") == ["100"]
    assert "include_messages" not in query
    page = int(query.get("cursor", ["0"])[0])
    if SCENARIO == "discussion-byte-padding": response(b" " * (8 * 1024 * 1024) + b'{"items":null,"event_cursor":"5"}')
    if SCENARIO == "discussion-byte-cumulative":
        response(b" " * (5 * 1024 * 1024) + json.dumps({"items": [discussion_summary(page + 1)], "event_cursor": "5", "next_cursor": str(page + 1)}).encode())
    if SCENARIO == "discussion-byte-escapes":
        response(b'{"items":null,"event_cursor":"5","unknown":"' + b'\\u0020' * 1400000 + b'"}')
    if SCENARIO == "discussion-malformed": response({"items": "bad", "event_cursor": "5"})
    if SCENARIO == "discussion-empty": response({"items": None, "event_cursor": "5"})
    if SCENARIO == "discussion-overflow": response({"items": [discussion_summary(i) for i in range(101)], "event_cursor": "5"})
    if SCENARIO == "discussion-bad-cursor": response({"items": [], "event_cursor": "5", "next_cursor": "bad\nvalue"})
    if SCENARIO == "discussion-cap":
        response({"items": [discussion_summary(page + 1)], "next_cursor": str(page + 1), "event_cursor": "5"})
    i = 1 if page == 0 or SCENARIO == "discussion-duplicate" else 2
    response({"items": [discussion_summary(i)], "next_cursor": "1" if page == 0 or SCENARIO == "discussion-loop" else "", "event_cursor": str(5 + page)})

if path == CHANGE_PATH + "/discussions/discussion_1":
    if SCENARIO == "discussion-detail-byte-padding": response(b" " * (8 * 1024 * 1024) + b'{}')
    reply = {"id": "reply_1", "author": "agent", "identity": {"kind": "agent", "run_id": "run_1"}, "body": "", "created_at": "2026-11-08T00:01:00Z"}
    message = {"id": "message_1", "etag": "message-etag", "author": "alice", "identity": {"kind": "user"}, "body": "Original body", "created_at": "2026-11-08T00:00:00Z", "replies": [reply]}
    if SCENARIO == "discussion-duplicate-message": reply["id"] = "message_1"
    if SCENARIO == "discussion-missing-body": del message["body"]
    if SCENARIO == "discussion-large-body": message["body"] = "x" * 65537
    if SCENARIO == "discussion-too-many-messages": message["replies"] = [dict(reply, id="reply_" + str(i)) for i in range(1001)]
    response({"discussion": discussion_summary(2 if SCENARIO == "discussion-wrong-id" else 1), "messages": [message], "event_cursor": "6"})

# Findings follow ReviewCommentJSON in the regional OpenAPI plus the fields the
# v0.13.7 CLI decodes and OpenAPI omits (title, suggested_changes, outgoing_links).
# No captured Entire response exists for this route yet.
def finding(i):
    agent = i == 2
    person = {"kind": "account", "account_id": "account_1", "display_name": "Alice",
              "avatar_url": None, "handles": [{"provider": "github", "handle": "alice", "is_primary": True}]}
    runner = {"kind": "agent", "account_id": None, "display_name": None, "avatar_url": None, "handles": None,
              "agent": {"id": "agent_1", "name": "Security reviewer"}, "run_id": "run_1"}
    row = {"id": "finding_" + str(i), "trail_id": DECOY if SCENARIO == "findings-cross" else CHANGE,
           "repo_id": REPO, "review_id": "review_1", "code_version_id": "version_" + str(i),
           "actor_id": "svc_runner" if agent else "account_1",
           "actor_display_name": "Review runner" if agent else "Alice",
           "actor_identity": runner if agent else person,
           "title": "Unchecked input" if agent else None,
           "body": "Validate the value before use." if agent else "Why is this public?\nIt was private before.",
           "severity": "high" if agent else None, "confidence": 0.8 if agent else None,
           "status": "dismissed" if agent else "open", "status_reason": None,
           "status_actor_id": None, "status_actor_display_name": None, "status_actor_identity": None,
           "status_changed_at": None, "status_source": None, "status_actor_kind": None,
           "stale_outcome": "stale" if agent else "current",
           "stale_checked_at": "2026-11-08T00:02:00Z", "stale_checked_code_version_id": "version_head",
           "client_id": None, "client_id_hash": None,
           "created_at": "2026-11-08T00:00:00Z", "updated_at": "2026-11-08T00:01:00Z",
           "location": {"id": "location_" + str(i), "review_comment_id": "finding_" + str(i),
                        "code_version_id": "version_" + str(i),
                        "granularity": "range" if agent else "whole_change",
                        "file_path": "new.txt" if agent else None,
                        "start_line": 1 if agent else None, "start_column": None,
                        "end_line": 1 if agent else None, "end_column": None,
                        "selected_text": "new" if agent else None, "nearby_text": None, "language": None},
           "discussion_id": "discussion_2" if agent else None,
           "discussion_message_count": 1 if agent else 0}
    if agent:
        row["source"] = {"agent": {"id": "agent_1", "name": "Security reviewer"}, "run_id": "run_1"}
        row["suggested_changes"] = [{"id": "change_1", "review_comment_id": "finding_2", "code_version_id": "version_2",
                                     "change_type": "unified_diff", "patch": "--- a/new.txt\n+++ b/new.txt\n@@ -1 +1 @@\n-new\n+checked\n",
                                     "instruction": None, "expected_file_path": "new.txt", "expected_file_hash": "blob",
                                     "expected_start_line": 1, "expected_end_line": 1, "expected_lines": "new\n",
                                     "created_by": "svc_runner", "created_at": "2026-11-08T00:00:00Z",
                                     "updated_at": "2026-11-08T00:00:00Z"}]
        row["outgoing_links"] = [{"source_comment_id": "finding_2", "target_comment_id": "finding_1", "link_type": "related"}]
    if SCENARIO == "findings-malformed" and i == 2:
        del row["status"]
    return row

# findings-placement: one finding per placement outcome against the fixture diff.
# Coordinates are taken to be in the head version; no captured response shows that.
def placed(i, review, granularity, path=None, line=None, text=None, title=None, severity="medium"):
    version = review.replace("review", "version")
    return dict(finding(2), id="finding_" + i, review_id=review, code_version_id=version,
                title=title, severity=severity, status="open",
                stale_outcome="stale" if review == "review_old" else "current",
                discussion_id=None, discussion_message_count=0, suggested_changes=None, outgoing_links=None,
                location={"id": "location_" + i, "review_comment_id": "finding_" + i, "code_version_id": version,
                          "granularity": granularity, "file_path": path, "start_line": line, "start_column": None,
                          "end_line": line, "end_column": None, "selected_text": text, "nearby_text": None,
                          "language": None})

PLACEMENT_FINDINGS = [
    placed("match", "review_head", "line", "new.txt", 1, "new", "Validate the new value", "high"),
    placed("moved", "review_head", "line", "data.json", 1, '{"value":1}', "Value changed underneath"),
    placed("stale", "review_old", "line", "new.txt", 1, "new", "Checked an earlier draft"),
    placed("renamed", "review_head", "line", "old.txt", 1, "old", "Named the file's old path"),
    placed("file", "review_head", "file", "run.sh", title="Script is now executable", severity="low"),
    placed("change", "review_head", "whole_change", title="Add a test for the rename"),
]

if path == CHANGE_PATH + "/reviews/comments":
    if query.get("stale") != ["any"] or query.get("include_dismissed") != ["true"] or query.get("per_page") != ["100"]:
        die("findings filters were not sent on this page")
    if SCENARIO == "findings-placement": response({"comments": PLACEMENT_FINDINGS, "event_cursor": "42"})
    if SCENARIO == "findings-unauthorized": response({"detail": "token expired"}, 401)
    if SCENARIO == "findings-missing": response({"detail": "not found"}, 404)
    if SCENARIO == "findings-empty": response({"comments": None, "event_cursor": "42"})
    if SCENARIO == "findings-byte-padding": response(b" " * (8 * 1024 * 1024) + b'{"comments":null,"event_cursor":"42"}')
    cursor = query.get("cursor", [None])[0]
    if SCENARIO == "findings-cap":
        page = int(cursor or "0")
        response({"comments": [finding(1) if page == 0 else dict(finding(1), id="finding_page_" + str(page))],
                  "next_cursor": str(page + 1), "event_cursor": str(42 + page)})
    if cursor is None:
        response({"comments": [finding(1)], "next_cursor": "opaque+/=page", "event_cursor": "42"})
    if cursor != "opaque+/=page":
        die("findings followed something other than next_cursor")
    if SCENARIO == "findings-loop":
        response({"comments": [finding(2)], "next_cursor": "opaque+/=page", "event_cursor": "43"})
    response({"comments": [finding(1) if SCENARIO == "findings-duplicate" else finding(2)], "event_cursor": "43"})

if path.startswith(CHANGE_PATH + "/reviews/"):
    review = path[len(CHANGE_PATH + "/reviews/"):]
    if query != {"per_page": ["1"]}:
        die("review detail read asked for more than its code version")
    if SCENARIO == "findings-review-denied": response({"detail": "denied"}, 403)
    heads = {"review_head": HEAD, "review_old": MOVED, "review_1": HEAD}
    if review not in heads:
        response({"detail": "not found"}, 404)
    version = "version_head" if review == "review_1" else review.replace("review", "version")
    response({"review": {"id": review, "trail_id": DECOY if SCENARIO == "findings-review-cross" else CHANGE,
                         "code_version_id": version, "actor_id": "svc_runner", "summary": None,
                         "started_at": "2026-11-08T00:00:00Z", "source_execution_id": None},
              "code_version": {"id": version, "trail_id": CHANGE, "repo_id": REPO, "base_ref": "main",
                               "head_ref": "feature/work", "base_sha": MERGE, "head_sha": heads[review],
                               "captured_at": "2026-11-08T00:00:00Z"},
              "counts": {"open": 1, "resolved": 0, "dismissed": 0, "stale": 0, "total": 1},
              "comments": [], "event_cursor": "44"})

if path == CHANGE_PATH:
    count = nth("detail")
    head = "d" * 40 if (SCENARIO == "moving" or SCENARIO == "discussion-moving") and count % 2 == 0 else HEAD
    if SCENARIO == "diff-lag-moving" and count > 1:
        head = MOVED
    base = "e" * 40 if SCENARIO == "moving-base" and count % 2 == 0 else BASE
    parent = {"id": TRAIL, "project_id": PROJECT, "host": FORGE, "project": "acme", "number": 42,
              "path": "/api/v1/" + FORGE + "/acme/trails/" + TRAIL,
              "jurisdiction": "us", "primary_processing_cell": "us-cell"}
    if SCENARIO == "wrong-parent":
        parent["host"] = "wrong-host"
    if SCENARIO == "gh-mixed-parent-case":
        parent["project"] = "Acme"
    if SCENARIO == "wrong-parent-id":
        parent["project_id"] = "01JNNNNNNNNNNNNNNNNNNNNNNN"
    if SCENARIO == "wrong-parent-number":
        parent["number"] = 43
    if SCENARIO == "wrong-parent-path":
        parent["path"] = "/api/v1/et/other/trails/" + TRAIL
    if SCENARIO == "moving-parent" and count % 2 == 0:
        parent["id"] = "01JNNNNNNNNNNNNNNNNNNNNNNN"
        parent["path"] = "/api/v1/" + FORGE + "/acme/trails/" + parent["id"]
    if SCENARIO == "missing-parent":
        parent = None
    detail = {"id": CHANGE, "number": 7, "base_sha": base,
              "head_sha": None if SCENARIO == "missing-pin" else head,
              "merge_base_sha": MERGE, "base": "main", "branch": None if SCENARIO == "merged" else "feature/work",
              "title": "Capture reasoning alongside code", "parent": parent,
              "status": "merged" if SCENARIO == "merged" else "mystery" if SCENARIO == "unknown-status" else "open",
              "ready_for_review": True, "body_document": {"text_snapshot": "Describe intent"},
              "author": {"login": "reviewer"}, "mergeability": None,
              "url": "https://evil.example/changes/7" if SCENARIO == "foreign-url"
              else "https://entire.com/et/acme/widget/changes/7",
              "reviewers": None if SCENARIO == "no-reviewers" else [
                  {"login": "alice", "status": "approved", "is_approval_stale": False,
                   "identity": {"kind": "account", "account_id": "account_3", "display_name": "Alice",
                                "avatar_url": None, "handles": None}},
                  {"login": "bob", "status": "approved", "is_approval_stale": True,
                   "identity": {"kind": "account", "account_id": "account_4", "display_name": None,
                                "avatar_url": None, "handles": None}},
                  {"login": "carol", "status": "changes_requested",
                   "identity": {"kind": "account", "account_id": None, "display_name": None,
                                "avatar_url": None, "handles": None}},
              ]}
    if SCENARIO.startswith("resolve-"):
        detail.update(base_sha=None, merge_base_sha=None, base="release/work+test&more")
        if SCENARIO == "resolve-missing":
            detail["base_missing"] = True
        if SCENARIO == "resolve-empty":
            detail["base"] = ""
        if SCENARIO == "resolve-bad-head":
            detail["head_sha"] = "HEAD"
        if SCENARIO == "resolve-merged":
            detail["status"] = "merged"
        if SCENARIO == "resolve-closed":
            detail["status"] = "closed"
        if SCENARIO == "resolve-branch-tilde":
            detail["base"] = "main~1"
        if SCENARIO == "resolve-branch-dotdot":
            detail["base"] = "main..x"
        if SCENARIO == "resolve-branch-double-slash":
            detail["base"] = "release//foo"
        if SCENARIO == "resolve-branch-head":
            detail["base"] = "HEAD"
        if SCENARIO == "resolve-base-conflict":
            detail["base_sha"] = MOVED
        if SCENARIO == "resolve-merge-conflict":
            detail["merge_base_sha"] = MOVED
        if SCENARIO == "resolve-supplied-base-moved":
            detail["base_sha"] = MOVED
    if SCENARIO == "missing-branch":
        del detail["branch"]
    if SCENARIO == "bad-branch":
        detail["branch"] = "feature/\x07work"
    if SCENARIO == "source-branch":
        del detail["branch"]
        detail["headBranch"] = "feature/head"
    response(detail)

if path == "/api/v1/git/repos/" + REPO + "/merge-base":
    if backend != "cell" or not SCENARIO.startswith("resolve-"):
        die("unexpected merge-base request")
    if SCENARIO == "resolve-supplied-base-moved":
        problem(500)
    if query != {"commitA": ["release/work+test&more"], "commitB": [HEAD]}:
        die("merge-base did not resolve the base branch against the exact head")
    count = nth("merge-base")
    if SCENARIO == "resolve-lag" and count == 1:
        problem(404, "object-missing")
    if SCENARIO == "resolve-lag" and count == 2:
        problem(503, headers={"Retry-After": "0"})
    tip = MOVED if SCENARIO == "resolve-moving-base" and count % 2 == 0 else BASE
    if SCENARIO == "resolve-move-before-retry" and count > 1:
        tip = MOVED
    ancestor = MOVED if SCENARIO == "resolve-moving-merge" and count % 2 == 0 else MERGE
    resolved = [tip, HEAD]
    if SCENARIO == "resolve-wrong-head":
        resolved[1] = MOVED
    if SCENARIO == "resolve-short":
        resolved.pop()
    response({"mergeBaseSHA": ancestor, "resolvedSHAs": resolved})


# A Change that moves while a replica lags is read again at its new head.
HEADS = [HEAD, MOVED] if SCENARIO == "diff-lag-moving" else [HEAD]

if path == CHANGE_PATH + "/approvals":
    if query:
        die("approval history takes no query")
    if SCENARIO == "approvals-absent":
        response({"detail": "approval route not available"}, status=404)
    if SCENARIO == "approvals-empty":
        response({"approvals": None})
    response({"approvals": [
        {"id": "approval_1", "author": "bob", "event": "approve", "body": None,
         "commit_sha": "d" * 40, "created_at": "2026-11-07T09:00:00Z"},
        {"id": "approval_2", "author": "alice", "event": "approve", "body": "Looks right",
         "commit_sha": HEAD, "created_at": "2026-11-08T10:15:00Z"},
        {"id": "approval_3", "author": "carol", "event": "request_changes", "body": "Keep the old name",
         "commit_sha": HEAD, "created_at": "2026-11-08T11:00:00Z"},
    ]})

if path == "/api/v1/repos/" + REPO + "/checkpoint-status":
    if query:
        die("checkpoint status takes no query")
    if SCENARIO in ("checkpoint-status-denied", "checkpoint-status-permission-404"):
        if SCENARIO.endswith("permission-404"):
            problem(404, "https://entire.com/errors/checkpoints/permission-denied")
        response({"detail": "checkpoint storage is not accessible"}, status=403)
    if SCENARIO == "checkpoint-status-500":
        problem(500)
    if SCENARIO == "checkpoint-status-no-access":
        response({"accessible": False})
    response({"accessible": True, "hasAccess": True, "status": "available"})

if path == "/api/v1/git/repos/" + REPO + "/commits":
    if query.get("ref", [None])[0] not in HEADS or query.get("notRef") != [MERGE]:
        die("commit list was not scoped to the immutable comparison range")
    token = query.get("pageToken", [None])[0]
    if SCENARIO == "commits-loop":
        response({"commits": [{"sha": HEAD}], "nextPageToken": "loop-token"})
    if SCENARIO == "commits-pages":
        page = int(token or "0")
        response({"commits": [{"sha": f"{page:040x}"}], "nextPageToken": str(page + 1)})
    if SCENARIO in ("commits-250", "commits-250-next", "checkpoints-cap-with-commits"):
        if token is not None:
            die("commit list followed a page after the commit cap")
        rows = [{"sha": f"{i + 1:040x}"} for i in range(249)] + [{"sha": HEAD}]
        next_token = None if SCENARIO == "commits-250" else "more"
        response({"commits": rows, "nextPageToken": next_token})
    if SCENARIO == "commits-over-250":
        if token is not None:
            die("commit list followed a page after the commit cap")
        rows = [{"sha": f"{i + 1:040x}"} for i in range(250)] + [{"sha": HEAD}]
        response({"commits": rows, "nextPageToken": None})
    if SCENARIO == "commits-multi-page":
        if token is None:
            response({"commits": [{"sha": HEAD}], "nextPageToken": "page-2"})
        if token != "page-2":
            die("commit list followed something other than nextPageToken")
        response({"commits": [{"sha": MOVED}], "nextPageToken": None})
    if token is not None:
        die("commit list followed an unexpected page")
    response({"commits": [{"sha": HEAD}, {"sha": MOVED}], "nextPageToken": None})

if path == "/api/v1/repos/" + REPO + "/checkpoints":
    expected_branch = None if SCENARIO in ("merged", "missing-branch", "bad-branch") else "feature/work"
    if SCENARIO == "source-branch":
        expected_branch = "feature/head"
    expected_query = {"limit": ["50"]}
    if expected_branch is not None:
        expected_query["branch"] = [expected_branch]
    if query != expected_query:
        die("checkpoint list did not request the bounded page size and Change branch")
    if SCENARIO == "checkpoints-permission-404":
        problem(404, "https://entire.com/errors/checkpoints/permission-denied")
    if SCENARIO == "checkpoints-not-found":
        problem(404)
    if SCENARIO == "checkpoints-500":
        problem(500)
    if SCENARIO == "checkpoints-wait":
        (ROOT / "checkpoints-waiting").write_text("ready")
        time.sleep(2)
    if SCENARIO == "checkpoints-denied":
        response({"detail": "checkpoint storage is not accessible"}, status=403)
    if SCENARIO == "checkpoints-empty":
        response({"checkpoints": None})
    if SCENARIO in ("checkpoints-cap", "checkpoints-cap-with-commits"):
        rows = [{"id": "cp_" + str(i), "agent": "Claude Code", "createdAt": "2026-11-08T10:15:00Z",
                 "commit": HEAD, "filesTouched": ["data.json"], "sessionCount": 1} for i in range(50)]
        response({"checkpoints": rows})
    if SCENARIO == "checkpoints-malformed":
        response({"checkpoints": "bad"})
    response({"checkpoints": [
        {"id": "cp_session_one", "agent": "Claude Code", "createdAt": "2026-11-08T10:15:00Z",
         "commit": HEAD, "filesTouched": ["data.json", "new.txt", "outside/notes.md"],
         "sessionCount": 2,
         "prompt": "PRIVATE CHECKPOINT PROMPT MUST NOT PERSIST",
         "summary": "PRIVATE CHECKPOINT SUMMARY MUST NOT PERSIST",
         "transcript": "PRIVATE CHECKPOINT TRANSCRIPT MUST NOT PERSIST",
         "messages": ["PRIVATE MESSAGE MUST NOT PERSIST"]},
        {"id": "2026-12/session:a1b2", "agent": "Codex", "createdAt": "2026-11-07T09:00:00Z",
         "commit": MOVED, "filesTouched": ["new.txt", "run.sh", "other/outside.rs"],
         "sessionCount": 1,
         "prompt": "PRIVATE CHECKPOINT PROMPT MUST NOT PERSIST",
         "summary": "PRIVATE CHECKPOINT SUMMARY MUST NOT PERSIST",
         "transcript": "PRIVATE CHECKPOINT TRANSCRIPT MUST NOT PERSIST"},
    ]})

if path == "/api/v1/repos/" + REPO + "/sessions":
    if query.get("head", [None])[0] not in HEADS or dict(query, head=[HEAD]) != {"base": [MERGE], "head": [HEAD], "limit": ["10"]}:
        die("session metadata was not scoped to the immutable comparison range")
    if SCENARIO == "sessions-denied":
        response({"detail": "session metadata is unavailable"}, status=403)
    if SCENARIO == "sessions-absent":
        response({"detail": "session route not indexed yet"}, status=404)
    if SCENARIO == "sessions-wait":
        (ROOT / "sessions-waiting").write_text("ready")
        time.sleep(2)
    session_scenario = SCENARIO[3:] if SCENARIO.startswith("gh-") else SCENARIO
    session_repo = {
        "sessions-wrong-owner": "other/widget",
        "sessions-wrong-repository": "acme/other",
        "sessions-wrong-empty": "acme/other",
        "sessions-wrong-placement": DECOY,
        "sessions-lowercase-placement": REPO.lower(),
        "sessions-repository-case": "ACME/Widget",
        "sessions-repository-placement": REPO,
    }.get(session_scenario, "acme/widget")
    response({"sessions": [] if session_scenario == "sessions-wrong-empty" else [{"sessionId": "session-one", "agent": "Claude Code",
                            "model": "claude-sonnet", "startedAt": "2026-10-26T12:00:00Z",
                            "lastActivityAt": "2026-10-26T12:30:00Z",
                            "prompt": "PRIVATE SESSION PROMPT MUST NOT PERSIST",
                            "displayName": "PRIVATE DISPLAY NAME MUST NOT PERSIST"}],
              "next_cursor": "opaque-next-page" if SCENARIO == "sessions-partial" else None,
              "repo_full_name": session_repo, "app_has_access": True,
              "session_branch_exists": True, "history_status": "complete",
              "history_complete": True, "source": "db"})

if path == "/api/v1/git/repos/" + REPO + "/compare":
    if query.get("head", [None])[0] not in HEADS or dict(query, head=[HEAD]) != {"base": [MERGE], "head": [HEAD], "includeStats": ["true"]}:
        die("comparison used mutable refs or target tip instead of frozen merge base")
    files = [
        {"path": "data.json", "status": "modified"},
        {"path": "new.txt", "previousPath": "old.txt", "status": "renamed"},
        {"path": "image.bin", "status": "modified", "binary": True},
        {"path": "empty.txt", "status": "added"},
        {"path": "run.sh", "status": "modified"},
    ]
    if SCENARIO == "large":
        files[0]["tooLarge"] = True
    if SCENARIO == "coverage":
        files.append({"path": "omitted.txt", "status": "modified"})
    response({"files": None if SCENARIO == "null-files" else files, "truncated": SCENARIO == "truncated"})

if path == "/api/v1/git/repos/" + REPO + "/diff":
    if query.get("head", [None])[0] not in HEADS or dict(query, head=[HEAD]) != {"base": [MERGE], "head": [HEAD]}:
        die("diff did not use immutable comparison pins")
    count = nth("diff")
    if SCENARIO == "resolve-move-before-retry" and count == 1:
        problem(429, headers={"Retry-After": "0"})
    if SCENARIO == "diff-lag-once" and count == 1:
        problem(404, "object-missing")
    if SCENARIO == "diff-lag-moving" and query["head"] == [HEAD]:
        problem(404, "object-missing")
    if SCENARIO == "diff-429-once" and count == 1:
        problem(429, headers={"Retry-After": "1"})
    if SCENARIO == "diff-wait":
        (ROOT / "diff-waiting").write_text("ready")
        problem(429, headers={"Retry-After": "8"})
    if SCENARIO == "diff-404-empty":
        response(None, 404)
    # diff-STATUS[-type-KIND][-after-SECONDS] answers every diff read with that failure.
    failure = re.fullmatch(r"diff-(\d{3})(?:-type-([a-z-]+?))?(?:-after-(\d+))?", SCENARIO)
    if failure:
        status, kind, after = failure.groups()
        problem(int(status), kind, {"Retry-After": after} if after else None)
    if SCENARIO in ("empty-diff", "null-files"):
        response(b"")
    response(b'''diff --git a/data.json b/data.json
index 1111111..2222222 100644
--- a/data.json
+++ b/data.json
@@ -1 +1 @@
-{"value":1}
\\ No newline at end of file
+{"value":2,"nested":{"x":3}}
\\ No newline at end of file
diff --git a/old.txt b/new.txt
similarity index 75%
rename from old.txt
rename to new.txt
--- a/old.txt
+++ b/new.txt
@@ -1 +1 @@
-old
+new
diff --git a/image.bin b/image.bin
index 3333333..4444444 100644
Binary files a/image.bin and b/image.bin differ
diff --git a/empty.txt b/empty.txt
new file mode 100644
index 0000000..e69de29
diff --git a/run.sh b/run.sh
old mode 100644
new mode 100755
''')

die("unexpected fixture endpoint: " + path)
