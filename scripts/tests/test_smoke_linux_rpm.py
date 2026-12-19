#!/usr/bin/env python3
"""Check fail-closed smoke orchestration without RPM tools, root, or a build.

Package-manager and ldd commands are mocked. The fresh Fedora release job
covers successful installation and the real installed binary/payload.
"""

import hashlib
from fnmatch import fnmatchcase
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest


REPO = Path(__file__).resolve().parents[2]
SCRIPT = REPO / "scripts/smoke-linux-rpm.sh"
PACKAGE = "diffz-0.3.1-1.fc44.x86_64.rpm"
IDENTITY = "diffz-0.3.1-1.fc44.x86_64"
LOADER_REQUIREMENTS = ("vulkan-loader(x86-64)", "libwayland-client(x86-64)")


class RpmSmokeTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="diffz-rpm-smoke-")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.packages = self.root / "packages with spaces"
        self.packages.mkdir()
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.log = self.root / "install-args"
        self.package = self.packages / PACKAGE
        self.package.write_bytes(b"mock RPM fixture\n")
        self.manifest(self.package)
        self.command("dnf", """#!/bin/sh
printf '%s\\n' "$@" > "$INSTALL_LOG"
exit "${INSTALL_STATUS:-0}"
""")
        self.command("rpm", """#!/bin/sh
if [ "$1" = -qp ] && [ "$3" = '%{NAME}' ]; then
  printf '%s' "${PACKAGE_NAME:-diffz}"
elif [ "$1" = -qp ] && [ "$3" = '[%{REQUIRENAME}\\n]' ]; then
  printf '%s' "$PACKAGE_REQUIREMENTS"
  exit "$REQUIREMENTS_STATUS"
elif [ "$1" = -qp ]; then
  printf '%s' "$PACKAGE_IDENTITY"
else
  printf '%s' "${INSTALLED_IDENTITY:-$PACKAGE_IDENTITY}"
fi
exit "${RPM_STATUS:-0}"
""")
        # Every otherwise-successful mock run stops here, before any absolute
        # installed-binary invocation. Never execute a host's /usr/bin/diffz.
        self.command("ldd", """#!/bin/sh
printf '%s\\n' "${LDD_OUTPUT:-mock loader failure}"
exit "${LDD_STATUS:-71}"
""")
        self.env = {key: value for key, value in os.environ.items()
                    if key not in ("BASH_ENV", "ENV")}
        self.env.update(
            PATH=f"{self.bin}{os.pathsep}{self.env['PATH']}",
            INSTALL_LOG=str(self.log),
            PACKAGE_IDENTITY=IDENTITY,
            INSTALL_STATUS="0",
            RPM_STATUS="0",
            PACKAGE_NAME="diffz",
            PACKAGE_REQUIREMENTS="\n".join(LOADER_REQUIREMENTS),
            REQUIREMENTS_STATUS="0",
            INSTALLED_IDENTITY=IDENTITY,
            LDD_STATUS="71",
            LDD_OUTPUT="mock loader failure",
        )

    def command(self, name, source):
        command = self.bin / name
        command.write_text(source)
        command.chmod(0o755)

    def manifest(self, package):
        digest = hashlib.sha256(package.read_bytes()).hexdigest()
        (self.packages / "SHA256SUMS").write_text(f"{digest}  {package.name}\n")

    def smoke(self, **overrides):
        return subprocess.run(
            ["bash", str(SCRIPT), str(self.packages)],
            cwd=self.root, env={**self.env, **overrides},
            text=True, capture_output=True,
        )

    def assert_no_install(self, result):
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertFalse(self.log.exists(), result.stdout + result.stderr)

    def test_rejects_no_rpm(self):
        self.package.unlink()
        self.assert_no_install(self.smoke())

    def test_rejects_ambiguous_rpms(self):
        (self.packages / "second.rpm").write_bytes(b"another RPM")
        self.assert_no_install(self.smoke())

    def test_rejects_missing_manifest(self):
        (self.packages / "SHA256SUMS").unlink()
        self.assert_no_install(self.smoke())

    def test_rejects_corrupted_rpm_before_install(self):
        self.package.write_bytes(b"corrupt RPM")
        self.assert_no_install(self.smoke())

    def test_rejects_manifest_that_only_checks_tarball(self):
        archive = self.packages / "diffz.tar.gz"
        archive.write_bytes(b"mock archive")
        self.manifest(archive)
        result = self.smoke()
        self.assert_no_install(result)
        self.assertIn("RPM checksum is missing", result.stderr)

    def test_rejects_malformed_manifest(self):
        with (self.packages / "SHA256SUMS").open("a") as manifest:
            manifest.write("not a checksum\n")
        self.assert_no_install(self.smoke())

    def test_rejects_other_package_name(self):
        self.assert_no_install(self.smoke(PACKAGE_NAME="unrelated"))

    def test_rejects_failed_rpm_query_even_with_matching_output(self):
        self.assert_no_install(self.smoke(RPM_STATUS="19"))

    def test_installs_exact_artifact_with_only_required_dependencies(self):
        result = self.smoke()
        self.assertEqual(result.returncode, 71, result.stdout + result.stderr)
        self.assertEqual(self.log.read_text().splitlines(), [
            "install", "-y", "--setopt=install_weak_deps=False",
            "--setopt=tsflags=", str(self.package),
        ])

    def test_rejects_each_missing_loader_requirement_before_install(self):
        for requirement in LOADER_REQUIREMENTS:
            with self.subTest(requirement=requirement):
                remaining = [name for name in LOADER_REQUIREMENTS
                             if name != requirement]
                result = self.smoke(PACKAGE_REQUIREMENTS="\n".join(remaining))
                self.assert_no_install(result)
                self.assertIn(f"required runtime dependency: {requirement}",
                              result.stderr)

    def test_rejects_empty_loader_requirements_before_install(self):
        self.assert_no_install(self.smoke(PACKAGE_REQUIREMENTS=""))

    def test_rejects_unqualified_wrong_arch_or_lookalike_requirements(self):
        for requirement in LOADER_REQUIREMENTS:
            name = requirement.split("(", 1)[0]
            for replacement in (name, f"{name}(x86-32)", f"{name}(aarch-64)",
                                f"{name}-devel(x86-64)", f"prefix-{requirement}"):
                with self.subTest(requirement=requirement, replacement=replacement):
                    requirements = [replacement if item == requirement else item
                                    for item in LOADER_REQUIREMENTS]
                    self.assert_no_install(self.smoke(
                        PACKAGE_REQUIREMENTS="\n".join(requirements)))

    def test_propagates_failed_requirement_query_with_valid_output(self):
        result = self.smoke(REQUIREMENTS_STATUS="31")
        self.assert_no_install(result)
        self.assertEqual(result.returncode, 31, result.stdout + result.stderr)

    def test_accepts_loader_names_among_other_generated_requirements(self):
        requirements = ["libc.so.6()(64bit)", *reversed(LOADER_REQUIREMENTS),
                        "fontconfig", "dejavu-sans-mono-fonts"]
        result = self.smoke(PACKAGE_REQUIREMENTS="\n".join(requirements))
        self.assertEqual(result.returncode, 71, result.stdout + result.stderr)
        self.assertTrue(self.log.exists(), result.stdout + result.stderr)

    def test_spec_declares_matching_architecture_runtime_loaders(self):
        spec = (REPO / "packaging/linux/rpm/diffz.spec").read_text()
        # The smoke metadata names are deliberately scoped to the current target.
        self.assertRegex(spec, r"(?m)^BuildArch:\s+x86_64$")
        for requirement in LOADER_REQUIREMENTS:
            name = requirement.split("(", 1)[0]
            with self.subTest(requirement=requirement):
                self.assertRegex(
                    spec, rf"(?m)^Requires:\s+{re.escape(name)}%\{{\?_isa\}}$")

    def test_propagates_failed_install(self):
        result = self.smoke(INSTALL_STATUS="23")
        self.assertEqual(result.returncode, 23, result.stdout + result.stderr)

    def test_rejects_installed_identity_mismatch(self):
        result = self.smoke(INSTALLED_IDENTITY="diffz-0.2.0-1.fc44.x86_64")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("does not match", result.stderr)

    def test_propagates_ldd_error(self):
        result = self.smoke(LDD_STATUS="29")
        self.assertEqual(result.returncode, 29, result.stdout + result.stderr)

    def test_rejects_missing_library_even_if_ldd_exits_successfully(self):
        result = self.smoke(LDD_STATUS="0", LDD_OUTPUT="libmissing.so => not found")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("unresolved shared libraries", result.stderr)


class RpmPackagePathTests(unittest.TestCase):
    """Exercise shell paths and status handling, not native RPM expansion."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="diffz-rpm-paths-")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.repo = self.root / "checkout with spaces"
        (self.repo / "scripts").mkdir(parents=True)
        self.script = self.repo / "scripts/package-linux-rpm.sh"
        shutil.copyfile(REPO / "scripts/package-linux-rpm.sh", self.script)
        (self.repo / "Cargo.toml").write_text('[workspace.package]\nversion = "0.0.0"\n')
        self.stage = self.repo / "fixture stage"
        (self.stage / "usr/bin").mkdir(parents=True)
        (self.stage / "usr/bin/diffz").write_bytes(b"synthetic staged payload\n")
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.log = self.root / "rpmbuild.json"
        shim = self.bin / "rpmbuild"
        shim.write_text('''#!/usr/bin/env python3
import json, os
from pathlib import Path
import sys
args = sys.argv[1:]
defines = dict(args[i + 1].split(" ", 1)
               for i, arg in enumerate(args) if arg == "--define")
source = Path(defines["_sourcedir"]) / "root/usr/bin/diffz"
Path(os.environ["RPM_PATH_LOG"]).write_text(json.dumps({
    "args": args, "defines": defines, "source_exists": source.is_file(),
}))
if not source.is_file():
    sys.exit(42)
status = int(os.environ["RPM_PATH_STATUS"])
if status:
    sys.exit(status)
package = Path(defines["_topdir"]) / "RPMS/x86_64/fixture.rpm"
package.parent.mkdir(parents=True, exist_ok=True)
package.write_bytes(b"synthetic marker, not an RPM\\n")
''')
        shim.chmod(0o755)
        self.env = {key: value for key, value in os.environ.items()
                    if key not in ("BASH_ENV", "ENV")
                    and not key.startswith(("DIFFZ_", "RPM_"))}
        self.env.update(PATH=f"{self.bin}{os.pathsep}{self.env['PATH']}",
                        DIFFZ_STAGE=str(self.stage), RPM_PATH_LOG=str(self.log),
                        RPM_PATH_STATUS="0")

    def package(self, **overrides):
        return subprocess.run(
            ["bash", str(self.script)], cwd=self.root,
            env={**self.env, **overrides}, text=True, capture_output=True,
        )

    def assert_packaged(self, result, dist, top):
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        record = json.loads(self.log.read_text())
        self.assertEqual(record["args"][0], "-bb")
        self.assertEqual(record["args"][-1], "packaging/linux/rpm/diffz.spec")
        self.assertEqual(record["defines"], {
            "_topdir": str(top.resolve()),
            "_sourcedir": str(top.resolve() / "SOURCES"),
            "diffz_version": "0.0.0",
        })
        self.assertTrue(record["source_exists"])
        self.assertEqual((dist / "fixture.rpm").read_bytes(),
                         b"synthetic marker, not an RPM\n")
        self.assertEqual((self.stage / "usr/bin/diffz").read_bytes(),
                         b"synthetic staged payload\n")

    def test_default_directories_and_version(self):
        self.stage = self.repo / "dist/linux-root"
        self.stage.parent.mkdir()
        shutil.move(self.env.pop("DIFFZ_STAGE"), self.stage)
        self.assert_packaged(self.package(), self.repo / "dist", self.repo / "dist/rpmbuild")

    def test_relative_output_directory(self):
        self.assert_packaged(self.package(DIFFZ_DIST="relative-output"),
                             self.repo / "relative-output", self.repo / "relative-output/rpmbuild")

    def test_absolute_output_directory(self):
        dist = self.root / "absolute-output"
        self.assert_packaged(self.package(DIFFZ_DIST=str(dist)), dist, dist / "rpmbuild")

    def test_absolute_build_directory(self):
        top = self.root / "absolute-build"
        self.assert_packaged(self.package(RPM_TOPDIR=str(top)), self.repo / "dist", top)

    def test_relative_build_directory_creates_output(self):
        self.assert_packaged(self.package(RPM_TOPDIR="relative-build"),
                             self.repo / "dist", self.repo / "relative-build")

    def test_absolute_output_with_relative_build_directory(self):
        dist = self.root / "absolute-output"
        self.assert_packaged(self.package(DIFFZ_DIST=str(dist), RPM_TOPDIR="relative-build"),
                             dist, self.repo / "relative-build")

    def test_shell_keeps_paths_with_spaces_in_single_arguments(self):
        dist = self.root / "output with spaces"
        top = self.root / "build with spaces"
        self.assert_packaged(self.package(DIFFZ_DIST=str(dist), RPM_TOPDIR=str(top)), dist, top)

    def test_packager_failure_is_propagated_without_collecting_stale_output(self):
        dist = self.repo / "dist"
        stale = dist / "rpmbuild/RPMS/x86_64/stale.rpm"
        stale.parent.mkdir(parents=True)
        stale.write_bytes(b"stale marker\n")
        result = self.package(RPM_PATH_STATUS="37")
        self.assertEqual(result.returncode, 37, result.stdout + result.stderr)
        self.assertTrue(self.log.is_file())
        self.assertFalse((dist / "stale.rpm").exists())
        self.assertNotIn("Created RPM", result.stdout)

    def test_missing_stage_does_not_invoke_packager(self):
        result = self.package(DIFFZ_STAGE=str(self.root / "missing-stage"))
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(self.log.exists())
        self.assertNotIn("Created RPM", result.stdout)

    def test_output_copy_failure_does_not_report_success(self):
        (self.repo / "dist/fixture.rpm").mkdir(parents=True)
        result = self.package()
        self.assertNotEqual(result.returncode, 0)
        self.assertTrue(self.log.is_file())
        self.assertNotIn("Created RPM", result.stdout)


class ReleaseWiringTests(unittest.TestCase):
    def setUp(self):
        self.workflow = (REPO / ".github/workflows/linux-release.yml").read_text()

    def section(self, name, indent=0, source=None):
        padding = " " * indent
        match = re.search(
            rf"(?ms)^{padding}{re.escape(name)}:\n(.*?)(?=^{padding}\S|\Z)",
            self.workflow if source is None else source,
        )
        self.assertIsNotNone(match, name)
        return match.group(1)

    def job(self, name):
        return self.section(name, indent=2, source=self.section("jobs"))

    def test_fresh_smoke_consumes_build_artifact_and_gates_existing_publish(self):
        build = self.job("linux")
        self.assertIn("    container: fedora:44\n", build)
        self.assertIn("cargo build --locked --release -p diffz\n", build)
        self.assertIn("name: diffz-linux-release\n", build)
        self.assertIn("retention-days: 1\n", build)
        smoke = self.job("linux-smoke")
        self.assertIn("    needs: linux\n", smoke)
        self.assertIn("    container: fedora:44\n", smoke)
        self.assertIn("name: diffz-linux-release\n", smoke)
        self.assertIn("run: bash scripts/smoke-linux-rpm.sh dist\n", smoke)
        self.assertNotIn("continue-on-error", smoke)
        self.assertNotIn("cargo ", smoke)
        self.assertNotIn("dnf ", smoke)
        publish = self.job("publish")
        needs = re.search(r"(?m)^    needs: \[([^\]]+)\]$", publish)
        self.assertIsNotNone(needs)
        self.assertIn("linux-smoke", [name.strip() for name in needs.group(1).split(",")])
        self.assertNotIn("always()", publish)
        self.assertEqual(self.workflow.count('gh release create '), 1)

    def test_pull_requests_cover_fedora_build_and_packaging_inputs(self):
        events = self.section("on")
        pull_request = self.section("pull_request", indent=2, source=events)
        paths = re.findall(r"(?m)^      - '([^']+)'$", pull_request)
        for path in (
            ".github/workflows/linux-release.yml", "Cargo.toml", "Cargo.lock",
            "rust-toolchain.toml", "vendor/gpui_platform_linux/src/gpui_platform_linux.rs",
            "packaging/linux/rpm/diffz.spec",
            "packaging/linux/io.github.zzwong.Diffz.desktop",
            "scripts/package-linux-rpm.sh", "scripts/package-linux-tarball.sh",
            "scripts/stage-linux.sh", "scripts/smoke-linux-rpm.sh",
            "scripts/tests/test_smoke_linux_rpm.py", "docs/linux.md",
            "LICENSE", "THIRD_PARTY_NOTICES.md",
        ):
            with self.subTest(path=path):
                self.assertTrue(any(fnmatchcase(path, pattern) for pattern in paths))
        self.assertFalse(any(fnmatchcase("crates/core/src/lib.rs", pattern) for pattern in paths))
        self.assertIn(
            "cancel-in-progress: ${{ github.event_name == 'pull_request' }}",
            self.section("concurrency"),
        )
        self.assertNotIn("pull_request_target", events)

    def test_pull_requests_only_run_existing_read_only_fedora_jobs(self):
        self.assertEqual(self.section("permissions").strip(), "contents: read")
        for name in ("linux", "linux-smoke"):
            with self.subTest(job=name):
                job = self.job(name)
                self.assertNotRegex(job, r"(?m)^    (if|permissions):")
                self.assertIn("          persist-credentials: false\n", job)
                self.assertNotIn("secrets.", job)
        for name in ("arch", "debian", "macos"):
            with self.subTest(job=name):
                self.assertIn(
                    "    if: ${{ github.event_name != 'pull_request' }}\n",
                    self.job(name),
                )

    def test_publication_remains_exclusive_to_version_tag_pushes(self):
        events = self.section("on")
        self.assertEqual(
            self.section("push", indent=2, source=events).strip(),
            "tags:\n      - 'v*'",
        )
        self.assertIn("  workflow_dispatch:\n", events)
        publish = self.job("publish")
        self.assertIn(
            "    if: ${{ github.event_name == 'push' && github.ref_type == 'tag' }}\n",
            publish,
        )
        self.assertIn("    needs: [linux, linux-smoke, arch, debian, macos]\n", publish)
        self.assertIn("      contents: write\n", publish)
        self.assertEqual(self.workflow.count("contents: write"), 1)


if __name__ == "__main__":
    unittest.main()
