"""Check the capture inventory and redaction without printing private matches."""
import base64
import json
import os
from pathlib import Path
import re
import sys

root = Path(sys.argv[1])
denylist = os.environ.get("DIFFZ_FIXTURE_DENYLIST_FILE")
names = []
if denylist:
    names = [line.strip().casefold() for line in Path(denylist).read_text().splitlines()
             if line.strip()]

JWT_CANDIDATE = re.compile(r"(?<![A-Za-z0-9_-])([A-Za-z0-9_-]{4,})\.([A-Za-z0-9_-]{4,})\.([A-Za-z0-9_-]*)(?![A-Za-z0-9_-])")

patterns = {
    "JWT": re.compile(r"eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]*"),
    "email": re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}"),
    "credential": re.compile(r"bearer\s|basic\s+[a-z0-9+/]{12}|gh[pousr]_|github_pat_|glpat-|"
                             r"-----BEGIN .*PRIVATE KEY|access_token|refresh_token|api_key|"
                             r'"(?:token|authorization|password|secret)"\s*:', re.I),
}


def decode_json_object(segment):
    padded = segment + "=" * (-len(segment) % 4)
    try:
        raw = base64.urlsafe_b64decode(padded.encode("ascii"))
        parsed = json.loads(raw.decode("utf-8"))
    except Exception:
        return False
    return isinstance(parsed, dict)


def has_jwt(text):
    for match in JWT_CANDIDATE.finditer(text):
        header, payload = match.group(1), match.group(2)
        if decode_json_object(header) and decode_json_object(payload):
            return True
    return False


def check_identity(row):
    # Names in the capture are placeholders, even when they lack an @ sign.
    for key, value in row.items():
        if key in ("login", "handle", "displayName", "display_name", "actor_display_name"):
            if value not in (None, "", "reviewer"):
                sys.exit("Unexpected Entire account name")
        if key == "providerUserId" and value != "100001":
            sys.exit("Unexpected provider user ID")
        if key in ("avatarUrl", "avatar_url") and value not in (None, "https://example.invalid/avatar.png"):
            sys.exit("Unexpected avatar URL")
    return row


def check(path, text):
    for kind, pattern in patterns.items():
        if pattern.search(text):
            sys.exit(f"{path.name}: possible {kind}")
    if has_jwt(text):
        sys.exit(f"{path.name}: possible JWT")
    if any(name in text.casefold() for name in names):
        sys.exit(f"{path.name}: deny-list match")


manifest = json.loads((root / "manifest.json").read_bytes())
if manifest.get("cli_version") != "0.13.7" or manifest.get("captured_at") != "2026-12-20":
    sys.exit("Missing or unexpected Entire capture metadata")
files = sorted(path for path in root.rglob("*") if path.is_file())
if sorted(manifest["files"] + ["manifest.json"]) != [p.relative_to(root).as_posix() for p in files]:
    sys.exit("Entire capture inventory differs from manifest")
for path in files:
    text = path.read_text()
    check(path, text)
    if path.suffix == ".json":
        # Check decoded strings too, including escaped addresses and handles.
        decoded = json.dumps(json.loads(text, object_hook=check_identity), ensure_ascii=False)
        check(path, decoded)
        if "@" in decoded:
            sys.exit(f"{path.name}: possible handle")
