"""Exercise the release command with synthetic run metadata and package bytes."""

import argparse
from contextlib import redirect_stdout
import hashlib
import io
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
import release

SHA = "a" * 40
TAG = "v1.2.3"
PRIVATE = "zzwong/builds"
PUBLIC = release.REPO


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        self.args = argparse.Namespace(tag=TAG, mac_repo=PRIVATE, hosted=False,
                                       mac_run=42, publish=False)
        self.linux = dict(path=".github/workflows/linux-release.yml", event="push",
                          head_branch=TAG, head_sha=SHA, repository=dict(full_name=PUBLIC),
                          status="completed", conclusion="success")
        self.mac = dict(path=".github/workflows/diffz-macos.yml", event="workflow_dispatch",
                        head_branch="main", repository=dict(full_name=PRIVATE), run_attempt=1,
                        display_title=f"Diffz package at {SHA}", actor=dict(login="zzwong"),
                        triggering_actor=dict(login="zzwong"), status="completed", conclusion="success")
        self.jobs = ["linux", "linux-smoke", "arch", "authorize", "mac", "macos"]
        self.jobs += [f"debian / .deb ({d}, amd64)" for d in release.DISTROS]
        self.private = dict(full_name=PRIVATE, private=True, fork=False)
        self.tag = dict(object=dict(type="commit", sha=SHA))
        self.change = lambda root: None
        self.published = {}
        self.enterContext(patch.object(release, "api", side_effect=self.api))
        self.enterContext(patch.object(release, "gh", side_effect=self.gh))
        self.enterContext(redirect_stdout(io.StringIO()))

    def api(self, path):
        if path.endswith("/jobs"):
            return dict(jobs=[dict(name=n, conclusion="success") for n in self.jobs])
        return {
            f"repos/{PRIVATE}": self.private,
            f"repos/{PUBLIC}/git/ref/tags/{TAG}": self.tag,
            f"repos/{PUBLIC}/actions/workflows/linux-release.yml/runs?event=push&branch={TAG}&head_sha={SHA}":
                dict(workflow_runs=[dict(id=41)]),
            f"repos/{PUBLIC}/actions/runs/41": self.linux,
            f"repos/{PUBLIC if self.args.hosted else PRIVATE}/actions/runs/42": self.mac,
        }[path]

    def gh(self, *args):
        if args[:2] == ("workflow", "run"):
            self.assertIn("task=package", args)
            self.assertIn(f"commit={SHA}", args)
            self.assertIn(f"source={TAG}", args)
            return f"https://github.com/{PRIVATE}/actions/runs/42"
        if args[:2] == ("release", "create"):
            self.assertIn("--verify-tag", args)
            self.assertIn(TAG, args)
            self.published = {Path(p).name: Path(p).read_bytes() for p in args[-9:]}
            return "published"
        self.assertEqual(args[:2], ("run", "download"))
        root = Path(args[args.index("-D") + 1])
        if args[2] == "41":
            for artifact, names in release.linux_packages("1.2.3").items():
                self.assertIn(artifact, args)
                self.artifact(root / artifact, names)
        else:
            self.assertIn(f"diffz-macos-{SHA}", args)
            self.artifact(root / TAG / "arm64", ["diffz-1.2.3-macos-arm64.dmg"])
            self.change(root / TAG / "arm64")

    def artifact(self, directory, names):
        directory.mkdir(parents=True)
        with (directory / "SHA256SUMS").open("w") as manifest:
            for name in names:
                data = name.encode()
                (directory / name).write_bytes(data)
                prefix = "./" if name.endswith(".deb") else ""
                manifest.write(f"{hashlib.sha256(data).hexdigest()}  {prefix}{name}\n")

    def test_default_dispatches_but_never_publishes(self):
        self.args.mac_run = None
        release.release(self.args)
        self.assertEqual(self.published, {})

    def test_published_manifest_uses_final_filenames_and_original_digests(self):
        self.args.publish = True
        release.release(self.args)
        lines = self.published.pop("SHA256SUMS").decode().splitlines()
        self.assertEqual(len(self.published), 8)
        self.assertIn("diffz_1.2.3-1.debian12_amd64.deb", self.published)
        self.assertEqual(lines, [f"{hashlib.sha256(data).hexdigest()}  {name}"
                                 for name, data in sorted(self.published.items())])

    def test_hosted_fallback_requires_tag_and_commit(self):
        self.args.hosted = True
        self.mac.update(path=".github/workflows/macos-package.yml", head_branch=TAG,
                        head_sha=SHA, repository=dict(full_name=PUBLIC))
        release.release(self.args)
        self.mac["head_sha"] = "b" * 40
        self.reject()

    def reject(self):
        self.args.publish = True
        with self.assertRaises(ValueError):
            release.release(self.args)
        self.assertFalse(self.published)

    def test_reject_ineligible_runs(self):
        for obj, field, value in [
            (self.private, "fork", True), (self.private, "private", False),
            (self.mac, "display_title", "Diffz package at stale"),
            (self.mac, "run_attempt", 2), (self.mac, "triggering_actor", dict(login="other")),
            (self.mac, "conclusion", "cancelled"), (self.mac, "head_branch", "topic"),
            (self.linux, "event", "pull_request"), (self.linux, "head_sha", "b" * 40),
            (self.linux, "path", ".github/workflows/ci.yml"),
            (self.linux, "conclusion", "failure"),
        ]:
            with self.subTest(field=field), patch.dict(obj, {field: value}):
                self.reject()
        self.jobs.remove("linux-smoke")
        self.reject()

    def test_moved_tag(self):
        self.change = lambda _: self.tag["object"].update(sha="b" * 40)
        self.reject()

    def test_reject_incomplete_or_modified_artifacts(self):
        for change in (
            lambda d: next(d.glob("*.dmg")).write_bytes(b"changed"),
            lambda d: next(d.glob("*.dmg")).unlink(),
            lambda d: (d / "unexpected.dmg").touch(),
            lambda d: (d / "SHA256SUMS").write_text(""),
            lambda d: (d / "SHA256SUMS").write_text((d / "SHA256SUMS").read_text() * 2),
            lambda d: (d / "SHA256SUMS").write_text("a" * 64 + "  ../other"),
        ):
            self.change = change
            self.reject()

    def test_hosted_mac_jobs_are_manual(self):
        workflows = ROOT / ".github/workflows"
        ci = (workflows / "ci.yml").read_text()
        self.assertIn("  macos:\n    if: github.event_name == 'workflow_dispatch'", ci)
        package = (workflows / "macos-package.yml").read_text()
        self.assertEqual(package.split("on:\n", 1)[1].split("permissions:")[0].strip(),
                         "workflow_dispatch:")
        self.assertIn("github.ref_type == 'tag'", package)
        for workflow in (ci, package):
            self.assertNotIn("self-hosted", workflow)
            self.assertNotIn("contents: write", workflow)


if __name__ == "__main__":
    unittest.main()
