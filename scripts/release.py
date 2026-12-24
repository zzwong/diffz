"""Join a tag build and one owner-requested Mac build using the maintainer's gh login."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

REPO = "zzwong/diffz"
OWNER = "zzwong"
DISTROS = ("debian12", "debian13", "ubuntu24.04", "ubuntu26.04")


def gh(*args):
    return subprocess.check_output(["gh", *args], text=True).strip()


def api(path):
    return json.loads(gh("api", path))


def tag_commit(tag):
    obj = api(f"repos/{REPO}/git/ref/tags/{tag}")["object"]
    if obj["type"] == "tag":
        obj = api(f"repos/{REPO}/git/tags/{obj['sha']}")["object"]
    if obj["type"] != "commit" or not re.fullmatch("[0-9a-f]{40}", obj["sha"]):
        raise ValueError("Expected a tag pointing to a commit")
    return obj["sha"]


def linux_run(tag, sha):
    path = f"repos/{REPO}/actions/workflows/linux-release.yml/runs"
    runs = api(f"{path}?event=push&branch={tag}&head_sha={sha}")["workflow_runs"]
    if len(runs) != 1:
        raise ValueError(f"Expected one Linux tag build for {tag}. Check Actions and retry.")
    return runs[0]["id"]


def request_mac(repo, tag, sha):
    if repo == REPO:
        args = ["macos-package.yml", "--ref", tag]
    else:
        args = ["diffz-macos.yml", "--ref", "main", "-f", "task=package",
                "-f", f"source={tag}", "-f", f"commit={sha}"]
    url = gh("workflow", "run", *args, "-R", repo)
    match = re.fullmatch(rf"https://github.com/{re.escape(repo)}/actions/runs/([0-9]+)", url)
    if not match:
        raise ValueError("Check Actions for the dispatched run and pass --mac-run ID")
    return int(match[1])


def verify_run(repo, run_id, workflow, event, ref, sha):
    path = f"repos/{repo}/actions/runs/{run_id}"
    run = api(path)
    if run["status"] != "completed":
        subprocess.run(["gh", "run", "watch", str(run_id), "-R", repo,
                        "--exit-status", "--interval", "60"], check=True)
        run = api(path)
    if (run["path"] != f".github/workflows/{workflow}" or run["event"] != event
            or run["head_branch"] != ref or run["repository"]["full_name"] != repo):
        raise ValueError(f"Unexpected workflow or ref for {repo} run {run_id}")
    if repo == REPO:
        if run["head_sha"] != sha:
            raise ValueError("Public build is for a different commit")
    elif (run["display_title"] != f"Diffz package at {sha}" or run["run_attempt"] != 1
          or run["actor"]["login"] != OWNER or run["triggering_actor"]["login"] != OWNER):
        raise ValueError("Expected an owner-requested package for this commit")
    if run["conclusion"] != "success":
        raise ValueError(f"{repo} run {run_id} did not succeed")
    jobs = api(path + "/jobs")["jobs"]
    passed = {job["name"] for job in jobs if job["conclusion"] == "success"}
    if event == "push":
        required = {"linux", "linux-smoke", "arch"}
        required.update(f"debian / .deb ({distro}, amd64)" for distro in DISTROS)
    else:
        required = {"macos"} if repo == REPO else {"authorize", "mac"}
    if not required <= passed:
        raise ValueError(f"Missing successful jobs: {sorted(required - passed)}")


def linux_packages(version):
    return {
        "diffz-linux-release": {f"diffz-{version}-1.fc44.x86_64.rpm",
                                f"diffz-{version}-linux-x86_64.tar.gz"},
        "diffz-arch-release": {f"diffz-{version}-1-x86_64.pkg.tar.zst"},
        **{f"diffz-{d}-amd64": {f"diffz_{version}-1~{d}_amd64.deb"} for d in DISTROS},
    }


def collect(directory, expected, output):
    # A Mac artifact can include the version and architecture as parent directories.
    files = list(directory.rglob("*"))
    if any(p.is_symlink() for p in files):
        raise ValueError("Unexpected symlink in artifact")
    files = [p for p in files if p.is_file()]
    if len(files) != len(expected) + 1 or {p.name for p in files} != expected | {"SHA256SUMS"}:
        raise ValueError(f"Unexpected artifact contents in {directory.name}")
    manifest = next(p for p in files if p.name == "SHA256SUMS")
    seen = set()
    for line in manifest.read_text().splitlines():
        match = re.fullmatch(r"([0-9a-f]{64})  (?:\./)?([^/]+)", line)
        if not match or match[2] not in expected or match[2] in seen:
            raise ValueError(f"Invalid checksum entry in {directory.name}")
        name = match[2]
        seen.add(name)
        dest = output / name.replace("~", ".")
        if dest.exists():
            raise ValueError(f"Duplicate destination {dest.name}")
        shutil.copyfile(manifest.parent / name, dest)
        with dest.open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != match[1]:
                raise ValueError(f"Checksum mismatch for {name}")
        yield dest.name, match[1]
    if seen != expected:
        raise ValueError(f"Missing checksums in {directory.name}")


def assemble(root, version):
    output = root / "release"
    output.mkdir()
    packages = linux_packages(version)
    packages["mac"] = {f"diffz-{version}-macos-arm64.dmg"}
    sums = [item for folder, names in packages.items()
            for item in collect(root / folder, names, output)]
    manifest = output / "SHA256SUMS"
    manifest.write_text("".join(f"{digest}  {name}\n" for name, digest in sorted(sums)))
    print(manifest.read_text(), end="")
    return output


def release(args):
    tag, repo = args.tag, REPO if args.hosted else args.mac_repo
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
        raise ValueError("Expected vX.Y.Z")
    if not args.hosted:
        if not re.fullmatch(rf"{OWNER}/[A-Za-z0-9_.-]+", repo):
            raise ValueError("Expected an owner-controlled Mac repository")
        private = api(f"repos/{repo}")
        if not private["private"] or private["fork"] or private["full_name"] != repo:
            raise ValueError("Expected a private non-fork Mac repository")
    sha = tag_commit(tag)
    linux = linux_run(tag, sha)
    mac = args.mac_run or request_mac(repo, tag, sha)
    print(f"{tag} at {sha}. Linux run {linux}. Reuse the Mac build with --mac-run {mac}.", flush=True)
    if repo == REPO:
        verify_run(repo, mac, "macos-package.yml", "workflow_dispatch", tag, sha)
    else:
        verify_run(repo, mac, "diffz-macos.yml", "workflow_dispatch", "main", sha)
    verify_run(REPO, linux, "linux-release.yml", "push", tag, sha)
    with tempfile.TemporaryDirectory(prefix="diffz-release-") as directory:
        root = Path(directory)
        names = [arg for name in linux_packages(tag[1:]) for arg in ("-n", name)]
        gh("run", "download", str(linux), "-R", REPO, "-D", directory, *names)
        gh("run", "download", str(mac), "-R", repo, "-D", str(root / "mac"),
           "-n", f"diffz-macos-{sha}")
        output = assemble(root, tag[1:])
        if sha != tag_commit(tag):
            raise ValueError("Release tag moved during verification")
        if args.publish:
            print(gh("release", "create", tag, "-R", REPO, "--verify-tag", "--generate-notes",
                     "--title", f"diffz {tag}", *map(str, sorted(output.iterdir()))))
        else:
            print("Verified all eight packages. No release was published.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tag")
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--mac-repo", help="Private owner/repository running the Mac build")
    source.add_argument("--hosted", action="store_true",
                        help="Request the public GitHub-hosted Mac fallback")
    parser.add_argument("--mac-run", type=int, help="Reuse a specific Mac workflow run")
    parser.add_argument("--publish", action="store_true", help="Create the release after verification")
    try:
        release(parser.parse_args())
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Release stopped: {error}\n")
