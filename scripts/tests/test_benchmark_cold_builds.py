"""Regression tests for the benchmark driver, not Rust performance samples.

The integration fixture uses real disposable Git worktrees and deliberately fake
compiler executables. Their timings must never be used as build measurements.
"""
from contextlib import contextmanager, redirect_stderr, redirect_stdout
import importlib.util
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

REPO = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("benchmark_cold", REPO / "scripts/benchmark-cold-builds.py")
BENCH = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BENCH)

FAKE_TOOL = r'''#!/usr/bin/env python3
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

tool = Path(sys.argv[0]).name
args = sys.argv[1:]
if tool == "rustup":
    if os.environ.get("FIXTURE_MISSING_TOOLCHAIN"):
        print("fixture toolchain is not installed")
        sys.exit(1)
    if args[0] == "which":
        print(Path(__file__).with_name(args[-1]))
        sys.exit(0)
    assert args[0] == "run", args
    os.environ["FIXTURE_SELECTED_TOOLCHAIN"] = args[1]
    tool, args = args[2], args[3:]

selected = os.environ.get("FIXTURE_SELECTED_TOOLCHAIN", "")
if any(arg in ("-V", "-Vv", "--version") for arg in args):
    suffix = "-nightly" if selected.startswith("nightly-") else ""
    if tool == "cargo" and os.environ.get("FIXTURE_STABLE_CARGO"):
        suffix = ""
    print(tool + " 1.100.0" + suffix + " (fixture only)")
    sys.exit(0)

operation = next(arg for arg in args if arg in ("fetch", "clean", "build", "test", "shutdown"))
profile = next((arg.split("=", 1)[1] for arg in args if arg.startswith("--profile=")),
               "test" if operation == "test" else "dev")
cwd = Path.cwd()
target = Path(os.environ["CARGO_TARGET_DIR"])
sources = {str(path): (cwd / path).read_text() for path in (
    "crates/core/src/patch.rs", "crates/ui/src/magnify.rs", "crates/app/src/main.rs")}
native_compilers = {}
if tool == "cargo" and operation in ("build", "test"):
    for variable in ("CC", "CXX"):
        command = [os.environ[variable], "--version"]
        output = subprocess.run(command, check=True, text=True, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT).stdout.strip()
        native_compilers[variable] = dict(command=command, output=output)
row = dict(tool=tool, operation=operation, args=args, selected_toolchain=selected,
           cwd=str(cwd), target=str(target), build_dir=os.environ["CARGO_BUILD_BUILD_DIR"],
           rustc=os.environ.get("RUSTC"), wrapper=os.environ.get("RUSTC_WRAPPER"),
           profile=profile, incremental=os.environ.get("CARGO_INCREMENTAL"),
           fingerprint=os.environ.get("CARGO_BUILD_FINGERPRINT"), sources=sources,
           native_compilers=native_compilers,
           source_mtimes={path: (cwd / path).stat().st_mtime_ns for path in sources})
marker = target / "fixture-seed"
if marker.exists():
    row["seed_mtime"] = marker.stat().st_mtime_ns
    row["seed_inode"] = marker.stat().st_ino
with Path(os.environ["FIXTURE_TRACE"]).open("a") as trace:
    trace.write(json.dumps(row) + "\n")
if tool == "bazel":
    if operation == "shutdown" and os.environ.get("FIXTURE_SHUTDOWN_FAILURE"):
        sys.exit(17)
    if operation == "build" and "--nobuild" not in args and os.environ.get("FIXTURE_BAZEL_FAILURE"):
        sys.exit(23)
    sys.exit(0)
if operation == "clean":
    assert args[args.index("--target-dir") + 1] == str(target), args
    shutil.rmtree(target, ignore_errors=True)
elif operation == "build":
    assert args[args.index("--target-dir") + 1] == str(target), args
    if profile == os.environ.get("FIXTURE_FAIL_PROFILE"):
        sys.exit(23)
    core = cwd / "crates/core/src/patch.rs"
    if "41_720" in core.read_text():
        if os.environ.get("FIXTURE_CONCURRENT_EDIT"):
            core.write_text("concurrent human edit\n")
        if os.environ.get("FIXTURE_FAIL_EDIT"):
            sys.exit(23)
    error_marker = "diffz-benchmark-deliberate-compile-error"
    broken = error_marker in sources["crates/app/src/main.rs"]
    if broken:
        behavior = os.environ.get("FIXTURE_ERROR_BEHAVIOR", "expected")
        if behavior == "concurrent":
            (cwd / "crates/app/src/main.rs").write_text("concurrent human edit\n")
        if behavior != "success":
            if behavior != "unrelated":
                print(("\x1b[31merror\x1b[0m: " if behavior == "color" else "error: ") + error_marker)
            (target / "fixture-error-seen").write_text("failed")
            sys.exit(127 if behavior == "missing" else 101)
    elif (target / "fixture-error-seen").exists() and os.environ.get("FIXTURE_FAIL_REPAIR"):
        sys.exit(23)
    timing = target / "cargo-timings/cargo-timing.html"
    timing.parent.mkdir(parents=True, exist_ok=True)
    timing.write_text("<title>Compiler fixture; not a performance sample</title>")
    if not marker.exists():
        marker.write_text("seeded fixture artifact")
    (target / "fixture-last-sources").write_text(json.dumps(sources))
'''


@contextmanager
def current_directory(path):
    previous = Path.cwd()
    os.chdir(path)
    try:
        yield
    finally:
        os.chdir(previous)


class SemanticEditTests(unittest.TestCase):
    def test_real_source_anchors_and_restoration(self):
        with tempfile.TemporaryDirectory(prefix="diffz-probes-") as temp:
            root = Path(temp)
            for kind, relative, replacements in BENCH.semantic_probes(["edit", "public-api"], 1):
                with self.subTest(kind=kind):
                    source = root / relative
                    source.parent.mkdir(parents=True, exist_ok=True)
                    original = (REPO / relative).read_bytes()
                    source.write_bytes(original)
                    with BENCH.semantic_edit(root, relative, replacements):
                        changed = source.read_bytes()
                        self.assertNotEqual(changed, original)
                        if kind == "app":
                            self.assertEqual(changed.count(b"diffz trial-1"), 1)
                            self.assertEqual(changed.replace(b"diffz trial-1", b"diffz"), original)
                    self.assertEqual(source.read_bytes(), original)

    def test_refuses_original_checkout_and_symlink_targets(self):
        with tempfile.TemporaryDirectory(prefix="diffz-probes-") as temp:
            checkout = Path(temp) / "checkout"
            root = Path(temp) / "owned"
            inside_dir = root / "real"
            checkout.mkdir()
            inside_dir.mkdir(parents=True)
            (root / "link").symlink_to(root / "target")
            (root / "inside").symlink_to(inside_dir, target_is_directory=True)
            (root / "outside").symlink_to(checkout, target_is_directory=True)
            with mock.patch.object(BENCH, "ROOT", checkout):
                cases = (
                    (checkout, "target"),
                    (root, "link"),
                    (root, "inside/target"),
                    (root, "outside/target"),
                    (root, "real/../target"),
                    (root, "../checkout/target"),
                    (root, str(root / "target")),
                )
                for base, relative in cases:
                    with self.subTest(helper="semantic_edit", base=base, relative=relative):
                        target = (base / relative).resolve()
                        target.write_bytes(b"original")
                        os.utime(target, (1, 1))
                        mtime = target.stat().st_mtime_ns
                        with self.assertRaisesRegex(RuntimeError, "owned source worktree"):
                            with BENCH.semantic_edit(base, relative, {b"original": b"changed"}):
                                self.fail("unsafe edit was allowed")
                        self.assertEqual(target.read_bytes(), b"original")
                        self.assertEqual(target.stat().st_mtime_ns, mtime)
                    with self.subTest(helper="compile_error", base=base, relative=relative):
                        target = (base / relative).resolve()
                        target.write_bytes(b"original")
                        os.utime(target, (1, 1))
                        mtime = target.stat().st_mtime_ns
                        with mock.patch.object(BENCH, "ERROR_SOURCE", relative):
                            with self.assertRaisesRegex(RuntimeError, "owned source worktree"):
                                with BENCH.compile_error(base):
                                    self.fail("unsafe compile_error was allowed")
                        self.assertEqual(target.read_bytes(), b"original")
                        self.assertEqual(target.stat().st_mtime_ns, mtime)
                parent_real = Path(temp) / "private-var"
                parent_root = parent_real / "owned"
                (parent_root / "real").mkdir(parents=True)
                parent_alias = Path(temp) / "var-alias"
                parent_alias.symlink_to(parent_real, target_is_directory=True)
                aliased_root = parent_alias / "owned"
                target = parent_root / "real" / "ok.rs"
                target.write_bytes(b"original")
                with BENCH.semantic_edit(aliased_root, "real/ok.rs", {b"original": b"changed"}):
                    self.assertEqual(target.read_bytes(), b"changed")
                self.assertEqual(target.read_bytes(), b"original")
                with mock.patch.object(BENCH, "ERROR_SOURCE", "real/ok.rs"):
                    with BENCH.compile_error(aliased_root):
                        self.assertEqual(target.read_bytes(), b"original" + BENCH.ERROR_EDIT)
                self.assertEqual(target.read_bytes(), b"original")


@unittest.skipUnless(shutil.which("git"), "Git is required for worktree safety regressions")
class HarnessTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="diffz-benchmark-test-")
        self.addCleanup(self.temp.cleanup)
        self.base = Path(self.temp.name)
        self.root = self.base / "repo"
        self.root.mkdir()
        self.bin = self.base / "bin"
        self.bin.mkdir()
        self.scratch = self.base / "scratch"
        self.scratch.mkdir()
        self.trace = self.base / "fixture-trace.jsonl"
        self.evidence = self.base / "evidence"
        self.write(".gitignore", "target/\n")
        self.write("Cargo.toml", '[workspace]\nmembers=[]\n')
        self.write("Cargo.lock", "# fixture only\n")
        self.write("rust-toolchain.toml", '[toolchain]\nchannel="1.99.0"\n')
        self.write(".cargo/config.toml", '[profile.fast-dev]\ninherits="dev"\n')
        self.write("crates/core/src/patch.rs", "pub struct ParseLimits {\n    pub max_files: usize,\n}\n"
                   "max_files: 10_000,\nmax_line_bytes: 1024 * 1024,\n")
        self.write("crates/ui/src/magnify.rs", "MAX_SCALE: f32 = 5.0;\nassert_eq!(window.magnification().scale, 4.0);\n")
        self.write("crates/app/src/main.rs", 'Some(format!("diffz {}", env!("CARGO_PKG_VERSION")))\n'
                   'let expected = format!("diffz {}", env!("CARGO_PKG_VERSION"));\n')
        self.write("scripts/bazel-trial.sh", '#!/usr/bin/env bash\nexec "$BAZEL" "$@"\n')
        for tool in ("cargo", "rustc", "rustup", "cc", "cxx", "bazel"):
            path = self.bin / tool
            path.write_text(FAKE_TOOL.replace("#!/usr/bin/env python3", "#!" + sys.executable, 1))
            path.chmod(0o755)
        self.env = {
            **os.environ, "PATH": str(self.bin) + os.pathsep + os.environ.get("PATH", ""),
            "TMPDIR": str(self.scratch), "CARGO_HOME": str(self.base / "cargo-home"),
            "BAZEL": str(self.bin / "bazel"), "FIXTURE_TRACE": str(self.trace),
            "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull,
            "CARGO_TARGET_DIR": str(self.root / "target/ordinary"),
            "CARGO_BUILD_BUILD_DIR": str(self.root / "target/ordinary-build"),
            "RUSTC_WRAPPER": "should-be-disabled",
        }
        for key in ("RUSTC", "RUSTC_BOOTSTRAP", "CARGO_BUILD_FINGERPRINT", "RUSTUP_TOOLCHAIN"):
            self.env.pop(key, None)
        self.git("init", "-q")
        self.git("config", "user.name", "Benchmark fixture")
        self.git("config", "user.email", "fixture@example.invalid")
        self.git("add", ".")
        self.git("-c", "commit.gpgsign=false", "commit", "-qm", "fixture")
        self.write("target/ordinary/keep", "ordinary target must survive")
        self.write("target/ordinary-build/keep", "ordinary build dir must survive")
        self.original = {relative: ((self.root / relative).read_bytes(), (self.root / relative).stat().st_mtime_ns)
                         for _, relative, _ in BENCH.semantic_probes(["edit", "public-api"], 1)}
        self.addCleanup(mock.patch.stopall)
        mock.patch.object(BENCH, "ROOT", self.root).start()
        mock.patch.dict(os.environ, self.env, clear=True).start()

    def write(self, relative, content):
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)

    def git(self, *args):
        result = subprocess.run(["git", *args], cwd=self.root, env=self.env, check=True,
                                text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        return result.stdout.strip()

    def invoke(self, *args):
        argv = ["--tool", "cargo", "--iterations", "1", "--jobs", "2",
                "--cc", str(self.bin / "cc"), "--cxx", str(self.bin / "cxx")]
        if "--preflight" not in args:
            argv += ["--output", str(self.evidence)]
        with redirect_stdout(io.StringIO()):
            BENCH.main(argv + list(args))

    def read_rows(self):
        return [json.loads(line) for line in (self.evidence / "measurements.jsonl").read_text().splitlines()]

    def compiler_calls(self):
        return [json.loads(line) for line in self.trace.read_text().splitlines()] if self.trace.exists() else []

    def assert_original_checkout(self):
        for relative, expected in self.original.items():
            path = self.root / relative
            self.assertEqual((path.read_bytes(), path.stat().st_mtime_ns), expected)
        self.assertEqual((self.root / "target/ordinary/keep").read_text(), "ordinary target must survive")
        self.assertEqual((self.root / "target/ordinary-build/keep").read_text(), "ordinary build dir must survive")

    def assert_native_compilers(self, cc, cxx):
        setup = json.loads((self.evidence / "setup.json").read_text())
        calls = [call for call in self.compiler_calls()
                 if call["tool"] == "cargo" and call["operation"] in ("build", "test")]
        self.assertTrue(calls)
        self.assertTrue(all(call["cwd"] != str(self.root) for call in calls))
        for variable, name, path in (("CC", "cc", cc), ("CXX", "cxx", cxx)):
            expected = str(path)
            self.assertTrue(Path(expected).is_absolute())
            self.assertEqual(setup["native_compilers"][variable], expected)
            checked = setup["tool_versions"][name]
            self.assertEqual(checked["command"], [expected, "--version"])
            for call in calls:
                self.assertEqual(call["native_compilers"][variable], checked)
        self.assertTrue(json.loads((self.evidence / "completion.json").read_text())["completed"])
        self.assertEqual(list(self.scratch.iterdir()), [])
        self.assert_original_checkout()

    def test_relative_native_compilers_remain_usable_in_worktrees(self):
        with current_directory(self.root):
            cc, cxx = Path("../bin/cc").absolute(), Path("../bin/cxx").absolute()
            self.invoke("--preflight", "--cargo-scenario", "noop", "--cc", "../bin/cc", "--cxx", "../bin/cxx")
            self.assertFalse(self.evidence.exists())
            self.assertEqual(self.compiler_calls(), [])
            self.invoke("--cargo-scenario", "noop", "--cc", "../bin/cc", "--cxx", "../bin/cxx")
        self.assert_native_compilers(cc, cxx)

    def test_relative_native_compilers_use_invocation_directory(self):
        caller = self.base / "caller/nested"
        caller.mkdir(parents=True)
        with current_directory(caller):
            cc, cxx = Path("../../bin/cc").absolute(), Path("../../bin/cxx").absolute()
            self.invoke("--cargo-scenario", "noop", "--cc", "../../bin/cc", "--cxx", "../../bin/cxx")
        self.assert_native_compilers(cc, cxx)

    def test_native_compiler_names_use_pinned_relative_path_entries(self):
        directory = self.base / "native-tools"
        directory.mkdir()
        for name, original in (("fixture-cc", "cc"), ("fixture-cxx", "cxx")):
            shutil.copy2(self.bin / original, directory / name)
        with current_directory(self.root), mock.patch.dict(os.environ, {
                "PATH": "../native-tools" + os.pathsep + os.environ["PATH"]}):
            cc = Path("../native-tools/fixture-cc").absolute()
            cxx = Path("../native-tools/fixture-cxx").absolute()
            self.invoke("--cargo-scenario", "noop", "--cc", "fixture-cc", "--cxx", "fixture-cxx")
        self.assert_native_compilers(cc, cxx)

    def test_native_compiler_symlink_names_and_spaces_are_preserved(self):
        directory = self.base / "native wrappers"
        directory.mkdir()
        (directory / "cc alias").symlink_to(self.bin / "cc")
        (directory / "cxx alias").symlink_to(self.bin / "cxx")
        with current_directory(self.root):
            cc = Path("../native wrappers/cc alias").absolute()
            cxx = Path("../native wrappers/cxx alias").absolute()
            self.invoke("--cargo-scenario", "noop", "--cc", "../native wrappers/cc alias",
                        "--cxx", "../native wrappers/cxx alias")
        self.assert_native_compilers(cc, cxx)
        setup = json.loads((self.evidence / "setup.json").read_text())
        self.assertTrue(setup["tool_versions"]["cc"]["output"].startswith("cc alias "))
        self.assertTrue(setup["tool_versions"]["cxx"]["output"].startswith("cxx alias "))

    def test_native_compiler_symlink_parent_segments_are_not_collapsed(self):
        directory = self.base / "native-target"
        (directory / "nested").mkdir(parents=True)
        for name in ("cc", "cxx"):
            shutil.copy2(self.bin / name, directory / name)
        (self.base / "native-link").symlink_to(directory / "nested", target_is_directory=True)
        with current_directory(self.root):
            cc = Path("../native-link/../cc").absolute()
            cxx = Path("../native-link/../cxx").absolute()
            self.invoke("--cargo-scenario", "noop", "--cc", "../native-link/../cc",
                        "--cxx", "../native-link/../cxx")
        self.assert_native_compilers(cc, cxx)

    def test_absolute_native_compiler_paths_are_unchanged(self):
        self.invoke("--cargo-scenario", "noop")
        self.assert_native_compilers(self.bin / "cc", self.bin / "cxx")

    def test_missing_native_compiler_fails_before_evidence(self):
        with current_directory(self.root):
            with self.assertRaisesRegex(SystemExit, "Missing required executable.*missing-cc"):
                self.invoke("--cargo-scenario", "noop", "--cc", "../bin/missing-cc")
        self.assertFalse(self.evidence.exists())
        self.assertEqual(self.compiler_calls(), [])
        self.assertEqual(list(self.scratch.iterdir()), [])
        self.assert_original_checkout()

    def test_nonexecutable_native_compiler_fails_before_evidence(self):
        compiler = self.bin / "nonexecutable-cxx"
        compiler.write_text("must not run\n")
        compiler.chmod(0o644)
        with current_directory(self.root):
            with self.assertRaisesRegex(SystemExit, "Missing required executable.*nonexecutable-cxx"):
                self.invoke("--cargo-scenario", "noop", "--cxx", "../bin/nonexecutable-cxx")
        self.assertFalse(self.evidence.exists())
        self.assertEqual(self.compiler_calls(), [])
        self.assertEqual(list(self.scratch.iterdir()), [])
        self.assert_original_checkout()

    def test_error_repair_preserves_failure_receipt_and_restores_source(self):
        self.invoke("--cargo-workload", "desktop", "--cargo-scenario", "error-repair")
        rows = self.read_rows()
        builds = [row for row in rows if row["phase"] == "build"]
        self.assertEqual([(row["scenario"], row["exit_code"]) for row in builds],
                         [("cold", 0), ("compile-error", 101), ("error-repair", 0)])
        calls = [call for call in self.compiler_calls() if call["operation"] == "build"]
        self.assertEqual(calls[0]["sources"], calls[2]["sources"])
        self.assertIn(BENCH.ERROR_MARKER, calls[1]["sources"][BENCH.ERROR_SOURCE])
        self.assertEqual(calls[1]["args"], calls[2]["args"])
        self.assertEqual(calls[1]["target"], calls[2]["target"])
        self.assertNotEqual(calls[1]["cwd"], str(self.root))
        self.assertFalse((self.evidence / "cargo-error-1-timing.html").exists())
        self.assertTrue((self.evidence / "cargo-repair-1-timing.html").exists())
        validation = next(row for row in rows if row["name"] == "cargo-error-1-validation")
        self.assertEqual(validation["build_exit_code"], 101)
        self.assertEqual(validation["expected_exit_code"], 101)
        self.assertTrue(validation["diagnostic_matched"])
        self.assertEqual(validation["exit_code"], 0)
        receipt = json.loads((self.evidence / "cargo-error-1-source.json").read_text())
        self.assertEqual(receipt["path"], BENCH.ERROR_SOURCE)
        self.assertNotEqual(receipt["original_sha256"], receipt["changed_sha256"])
        self.assertTrue(json.loads((self.evidence / "completion.json").read_text())["completed"])
        self.assertEqual(list(self.scratch.iterdir()), [])
        self.assert_original_checkout()

    def check_rejected_compile_error(self, behavior, code):
        with mock.patch.dict(os.environ, {"FIXTURE_ERROR_BEHAVIOR": behavior}):
            with self.assertRaisesRegex(RuntimeError, "did not produce the expected compile error"):
                self.invoke("--cargo-scenario", "error-repair")
        rows = self.read_rows()
        self.assertEqual(next(row for row in rows if row["name"] == "cargo-error-1")["exit_code"], code)
        self.assertFalse(any(row["scenario"] == "error-repair" for row in rows))
        self.assertFalse(json.loads((self.evidence / "completion.json").read_text())["completed"])
        self.assertEqual(list(self.scratch.iterdir()), [])
        self.assert_original_checkout()

    def test_error_repair_rejects_unexpected_success(self):
        self.check_rejected_compile_error("success", 0)

    def test_error_repair_rejects_unrelated_compile_failure(self):
        self.check_rejected_compile_error("unrelated", 101)

    def test_error_repair_rejects_command_failure(self):
        self.check_rejected_compile_error("missing", 127)

    def test_error_repair_failed_recovery_is_not_completed(self):
        with mock.patch.dict(os.environ, {"FIXTURE_FAIL_REPAIR": "1"}):
            with self.assertRaisesRegex(RuntimeError, "cargo-repair-1 failed"):
                self.invoke("--cargo-scenario", "error-repair")
        rows = self.read_rows()
        self.assertEqual(next(row for row in rows if row["name"] == "cargo-error-1")["exit_code"], 101)
        self.assertEqual(next(row for row in rows if row["name"] == "cargo-repair-1")["exit_code"], 23)
        self.assertFalse(json.loads((self.evidence / "completion.json").read_text())["completed"])
        self.assertEqual(list(self.scratch.iterdir()), [])
        self.assert_original_checkout()

    def test_error_repair_concurrent_edit_is_retained(self):
        with mock.patch.dict(os.environ, {"FIXTURE_ERROR_BEHAVIOR": "concurrent"}):
            with self.assertRaisesRegex(RuntimeError, "Source changed concurrently"):
                self.invoke("--cargo-scenario", "error-repair")
        completion = json.loads((self.evidence / "completion.json").read_text())
        self.assertFalse(completion["completed"])
        self.assertEqual(len(completion["retained_worktrees"]), 1)
        retained = Path(completion["retained_worktrees"][0])
        self.assertEqual((retained / BENCH.ERROR_SOURCE).read_text(), "concurrent human edit\n")
        self.assert_original_checkout()

    def test_error_repair_preflight_does_not_build(self):
        self.invoke("--preflight", "--cargo-scenario", "error-repair")
        self.assertEqual(self.compiler_calls(), [])
        self.assertFalse(self.evidence.exists())
        self.assertEqual(list(self.scratch.iterdir()), [])
        self.assert_original_checkout()

    def test_error_repair_accepts_colored_diagnostic(self):
        with mock.patch.dict(os.environ, {"FIXTURE_ERROR_BEHAVIOR": "color"}):
            self.invoke("--cargo-scenario", "error-repair")
        self.assertTrue(json.loads((self.evidence / "completion.json").read_text())["completed"])
        self.assert_original_checkout()

    def test_error_repair_fingerprint_pairs_and_unrelated_worktree(self):
        other = self.base / "unrelated-worktree"
        self.git("worktree", "add", "--detach", str(other), "HEAD")
        sentinel = other / "keep.txt"
        sentinel.write_text("unrelated worktree change")
        self.invoke("--cargo-scenario", "error-repair", "--cargo-toolchain", "nightly-2026-10-19",
                    "--cargo-fingerprint", "both", "--iterations", "2")
        rows = self.read_rows()
        errors = [row for row in rows if row["scenario"] == "compile-error" and row["phase"] == "build"]
        repairs = [row for row in rows if row["scenario"] == "error-repair"]
        self.assertEqual([row["fingerprint"] for row in errors], ["mtime", "content", "content", "mtime"])
        for error, repair in zip(errors, repairs):
            self.assertEqual(error["command"], repair["command"])
            self.assertEqual(error["target_dir"], repair["target_dir"])
            self.assertEqual(error["exit_code"], 101)
            self.assertEqual(repair["exit_code"], 0)
        self.assertEqual(len({row["target_dir"] for row in errors}), 2)
        self.assertEqual(sentinel.read_text(), "unrelated worktree change")
        self.assertIn(str(other), self.git("worktree", "list", "--porcelain"))
        self.assert_original_checkout()

    def test_error_repair_profile_pairs_keep_isolated_targets(self):
        self.invoke("--cargo-scenario", "error-repair", "--cargo-compare-profile", "fast-dev",
                    "--iterations", "2")
        builds = [row for row in self.read_rows() if row["phase"] == "build"]
        errors = [row for row in builds if row["scenario"] == "compile-error"]
        repairs = [row for row in builds if row["scenario"] == "error-repair"]
        self.assertEqual([row["cargo_profile"] for row in errors], ["dev", "fast-dev", "fast-dev", "dev"])
        self.assertTrue(all(row["exit_code"] == 101 for row in errors))
        for error, repair in zip(errors, repairs):
            self.assertEqual(error["command"], repair["command"])
            self.assertEqual(error["target_dir"], repair["target_dir"])
        self.assertEqual(len({row["target_dir"] for row in errors}), 2)
        self.assert_original_checkout()

    def test_legacy_cold_workload_and_tool_order_are_preserved(self):
        self.invoke("--tool", "both", "--iterations", "2")
        rows = self.read_rows()
        cold = [row["name"] for row in rows if row["phase"] == "build"]
        self.assertEqual(cold, ["cargo-cold-1", "bazel-cold-1", "bazel-cold-2", "cargo-cold-2"])
        builds = [call for call in self.compiler_calls() if call["tool"] == "cargo" and call["operation"] == "build"]
        self.assertTrue(all("--workspace" in call["args"] and "--all-features" in call["args"]
                            and "--all-targets" in call["args"] for call in builds))
        self.assertTrue((self.evidence / "cargo-timing-1.html").is_file())
        self.assertTrue(json.loads((self.evidence / "completion.json").read_text())["completed"])
        self.assertTrue(all(call["incremental"] == "1" for call in builds))
        tests = [row for row in rows if row["phase"] == "verification" and row["name"] == "cargo-tests"]
        self.assertEqual(tests[0]["cargo_profile"], "test")
        self.assert_original_checkout()

    def test_profile_pairs_alternate_with_isolated_targets_and_matching_edits(self):
        with mock.patch.dict(os.environ, {"CARGO_INCREMENTAL": "1"}):
            self.invoke("--cargo-workload", "desktop", "--cargo-profile", "dev",
                        "--cargo-compare-profile", "fast-dev", "--cargo-incremental", "off",
                        "--iterations", "2", "--cargo-scenario", "noop", "--cargo-scenario", "edit",
                        "--cargo-scenario", "fresh-worktree")
        rows = self.read_rows()
        cold = [row for row in rows if "-cold-" in row["name"]]
        self.assertEqual([row["cargo_profile"] for row in cold], ["dev", "fast-dev", "fast-dev", "dev"])
        self.assertEqual([row["iteration"] for row in cold], [1, 1, 2, 2])
        self.assertTrue(all(row["scenario"] == "cold" for row in cold))
        self.assertEqual([row["name"] for row in cold], ["cargo-profile-1-cold-1", "cargo-profile-2-cold-1",
                                                        "cargo-profile-2-cold-2", "cargo-profile-1-cold-2"])
        setup = json.loads((self.evidence / "setup.json").read_text())
        self.assertEqual(setup["cargo_profiles"], ["dev", "fast-dev"])
        self.assertEqual(setup["cargo_incremental"], "0")
        self.assertTrue(setup["source_snapshot"])
        builds = [call for call in self.compiler_calls() if call["operation"] == "build"]
        for call in builds:
            self.assertEqual(call["incremental"], "0")
            self.assertEqual(call["wrapper"], "")
            self.assertIn("--profile=" + call["profile"], call["args"])
            self.assertEqual(call["args"][call["args"].index("-p") + 1], "diffz")
            self.assertEqual(call["args"][call["args"].index("--bin") + 1], "diffz")
            self.assertEqual(call["target"], call["build_dir"])
            self.assertNotEqual(call["cwd"], str(self.root))
        for profile in ("dev", "fast-dev"):
            own = [call for call in builds if call["profile"] == profile]
            other = [call for call in builds if call["profile"] != profile]
            self.assertTrue({call["target"] for call in own}.isdisjoint(call["target"] for call in other))
        # Each profile observes the same sequence of source contents despite
        # reversed scheduling and fresh worktrees with independent file mtimes.
        source_sequences = {profile: [call["sources"] for call in builds if call["profile"] == profile]
                            for profile in ("dev", "fast-dev")}
        self.assertEqual(source_sequences["dev"], source_sequences["fast-dev"])
        fresh = [call for call in builds if "-fresh-" in call["cwd"]]
        self.assertEqual(len(fresh), 4)
        self.assertTrue(all("seed_mtime" in call for call in fresh))
        verification = [call for call in self.compiler_calls() if call["operation"] == "test"]
        self.assertEqual([call["profile"] for call in verification], ["dev", "fast-dev"])
        self.assertTrue(all("--all-features" in call["args"] and "--workspace" in call["args"] for call in verification))
        self.assertTrue(all(call["incremental"] == "0" for call in verification))
        profiled = [row for row in rows if row.get("cargo_profile") is not None]
        self.assertTrue(all(row["cargo_incremental"] == "0" for row in profiled))
        scenarios = {row["scenario"] for row in rows if row["phase"] == "build"}
        self.assertEqual(scenarios, {"cold", "noop", "fresh-worktree", "edit-core", "undo-core",
                                    "edit-ui", "undo-ui", "edit-app", "undo-app"})
        self.assertEqual(len([row for row in rows if row["phase"] == "restore"]), 4)
        self.assertEqual(list(self.scratch.iterdir()), [])
        self.assert_original_checkout()

    def test_failed_second_profile_is_not_a_completed_comparison(self):
        with mock.patch.dict(os.environ, {"FIXTURE_FAIL_PROFILE": "fast-dev"}):
            with self.assertRaisesRegex(RuntimeError, "cargo-profile-2-cold-1 failed"):
                self.invoke("--cargo-compare-profile", "fast-dev")
        failure = next(row for row in self.read_rows() if row["name"] == "cargo-profile-2-cold-1")
        self.assertEqual((failure["cargo_profile"], failure["exit_code"]), ("fast-dev", 23))
        completion = json.loads((self.evidence / "completion.json").read_text())
        self.assertFalse(completion["completed"])
        self.assertEqual(completion["retained_worktrees"], [])
        self.assertEqual(list(self.scratch.iterdir()), [])
        self.assert_original_checkout()

    def test_profile_comparison_rejects_dirty_source_even_without_reuse_scenarios(self):
        self.write("crates/core/src/patch.rs", "uncommitted change\n")
        with self.assertRaisesRegex(SystemExit, "clean, committed checkout"):
            self.invoke("--cargo-compare-profile", "fast-dev")
        self.assertFalse(self.evidence.exists())
        self.assertEqual(self.compiler_calls(), [])

    def test_profile_comparison_controls_reject_ambiguous_variants(self):
        extras = (["--cargo-profile", "fast-dev"], ["--tool", "both"],
                  ["--cargo-fingerprint", "both", "--cargo-toolchain", "nightly-2026-10-19"],
                  ["--cargo-arg=--release"], ["--cargo-incremental", "inherit"],
                  ["--cargo-compare-profile", ""])
        for extra in extras:
            with self.subTest(extra=extra), redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                BENCH.parse_args(["--preflight", "--tool", "cargo", "--cargo-compare-profile", "fast-dev", *extra])

    def test_paired_nightly_desktop_and_reuse_have_identical_inputs(self):
        self.invoke("--cargo-workload", "desktop", "--cargo-profile", "fast-dev",
                    "--cargo-toolchain", "nightly-2026-10-19", "--cargo-fingerprint", "both",
                    "--iterations", "2", "--cargo-scenario", "noop", "--cargo-scenario", "edit",
                    "--cargo-scenario", "fresh-worktree")
        rows = self.read_rows()
        cold = [row["name"] for row in rows if "-cold-" in row["name"]]
        self.assertEqual(cold, ["cargo-mtime-cold-1", "cargo-content-cold-1",
                                "cargo-content-cold-2", "cargo-mtime-cold-2"])
        self.assertTrue(all(row["schema_version"] == BENCH.SCHEMA_VERSION for row in rows))
        builds = [call for call in self.compiler_calls() if call["operation"] == "build"]
        for call in builds:
            self.assertEqual(call["selected_toolchain"], "nightly-2026-10-19")
            self.assertEqual(call["rustc"], str(self.bin / "rustc"))
            self.assertEqual(call["wrapper"], "")
            self.assertIn('build.fingerprint="' + call["fingerprint"] + '"', call["args"])
            self.assertIn("-Zchecksum-freshness", call["args"])
            self.assertIn("--profile=fast-dev", call["args"])
            self.assertEqual(call["args"][call["args"].index("-p") + 1], "diffz")
            self.assertEqual(call["args"][call["args"].index("--bin") + 1], "diffz")
            self.assertNotIn("--all-features", call["args"])
            self.assertNotIn("--workspace", call["args"])
            self.assertEqual(call["target"], call["build_dir"])
            self.assertNotEqual(call["cwd"], str(self.root))
        fresh = [call for call in builds if "-fresh-" in call["cwd"]]
        self.assertEqual(len(fresh), 4)
        for call in fresh:
            self.assertIn("seed_mtime", call, "fresh builds must receive actual copied artifacts")
            self.assertEqual(call["sources"], {path: value[0].decode() for path, value in self.original.items()})
        seed_modes = {mode: {call["target"] for call in builds if call["fingerprint"] == mode and "-fresh-" not in call["cwd"]}
                      for mode in ("mtime", "content")}
        self.assertTrue(seed_modes["mtime"].isdisjoint(seed_modes["content"]))
        edits = [row for row in rows if "-edit-" in row["name"]]
        self.assertEqual(len(edits), 12)
        self.assertEqual(len([row for row in rows if row["phase"] == "restore"]), 4)
        self.assertEqual(len([row for row in rows if row["phase"] == "verification"]), 2)
        self.assertEqual(len(self.git("worktree", "list", "--porcelain").split("worktree ")) - 1, 1)
        self.assertEqual(list(self.scratch.iterdir()), [])
        self.assert_original_checkout()

    def test_public_api_changes_layout_then_restores_each_iteration(self):
        self.invoke("--cargo-scenario", "public-api", "--iterations", "2")
        rows = [row for row in self.read_rows() if row["phase"] == "build"]
        self.assertEqual([row["scenario"] for row in rows], ["cold", "edit-public-api", "undo-public-api"] * 2)
        builds = [call["sources"] for call in self.compiler_calls() if call["operation"] == "build"]
        self.assertEqual(len(builds), 6)
        for i in (1, 2):
            cold, edited, restored = builds[3 * (i - 1):3 * i]
            self.assertEqual(cold, builds[0])
            self.assertEqual(restored, cold)
            self.assertEqual([path for path in cold if cold[path] != edited[path]], [BENCH.PATCH_SOURCE])
            self.assertIn(f"pub struct ParseLimits {{\n    pub benchmark_{i}: usize,", edited[BENCH.PATCH_SOURCE])
            self.assertIn(f"benchmark_{i}: 0,", edited[BENCH.PATCH_SOURCE])
        self.assert_original_checkout()

    def test_preflight_rejects_missing_and_ambiguous_anchors_only_when_selected(self):
        self.write(BENCH.PATCH_SOURCE, "max_files: 10_000,\n")
        self.write(BENCH.ERROR_SOURCE, self.original[BENCH.ERROR_SOURCE][0].decode() * 2)
        self.git("-c", "commit.gpgsign=false", "commit", "-qam", "drifted anchors")
        self.invoke("--preflight", "--cargo-scenario", "noop")
        for scenario, path in (("edit", BENCH.ERROR_SOURCE), ("public-api", BENCH.PATCH_SOURCE)):
            with self.subTest(scenario=scenario), self.assertRaisesRegex(SystemExit, path):
                self.invoke("--preflight", "--cargo-scenario", scenario)
        self.assertFalse(self.compiler_calls())
        self.assertFalse(self.evidence.exists())

    def test_failed_edit_restores_source_and_propagates_compile_failure(self):
        with mock.patch.dict(os.environ, {"FIXTURE_FAIL_EDIT": "1"}):
            with self.assertRaisesRegex(RuntimeError, "cargo-edit-core-1 failed"):
                self.invoke("--cargo-scenario", "edit")
        self.assertEqual(next(row for row in self.read_rows() if row["name"] == "cargo-edit-core-1")["exit_code"], 23)
        completion = json.loads((self.evidence / "completion.json").read_text())
        self.assertFalse(completion["completed"])
        self.assertEqual(completion["retained_worktrees"], [])
        self.assertEqual(list(self.scratch.iterdir()), [])
        self.assert_original_checkout()

    def test_concurrent_edit_is_preserved_in_retained_worktree(self):
        with mock.patch.dict(os.environ, {"FIXTURE_FAIL_EDIT": "1", "FIXTURE_CONCURRENT_EDIT": "1"}):
            with self.assertRaisesRegex(RuntimeError, "Source changed concurrently"):
                self.invoke("--cargo-scenario", "edit")
        completion = json.loads((self.evidence / "completion.json").read_text())
        self.assertFalse(completion["completed"])
        self.assertTrue(completion["cleanup_errors"])
        retained = [Path(path) for path in completion["retained_worktrees"]]
        self.assertEqual(len(retained), 1)
        self.assertEqual((retained[0] / "crates/core/src/patch.rs").read_text(), "concurrent human edit\n")
        self.assert_original_checkout()

    def test_bazel_shutdown_failure_invalidates_success(self):
        with mock.patch.dict(os.environ, {"FIXTURE_SHUTDOWN_FAILURE": "1"}):
            with self.assertRaisesRegex(RuntimeError, "Cleanup failed"):
                self.invoke("--tool", "bazel")
        completion = json.loads((self.evidence / "completion.json").read_text())
        self.assertFalse(completion["completed"])
        self.assertIn("bazel-shutdown exited 17", completion["cleanup_errors"])

    def test_partial_worktree_creation_keeps_hook_changes(self):
        hook = self.root / ".git/hooks/post-checkout"
        hook.write_text("#!/bin/sh\nprintf 'hook output\\n' > hook-created.txt\nexit 9\n")
        hook.chmod(0o755)
        with self.assertRaisesRegex(RuntimeError, "seed-checkout failed"):
            self.invoke("--cargo-scenario", "noop")
        completion = json.loads((self.evidence / "completion.json").read_text())
        self.assertFalse(completion["completed"])
        self.assertEqual(len(completion["retained_worktrees"]), 1)
        retained = Path(completion["retained_worktrees"][0])
        self.assertEqual((retained / "hook-created.txt").read_text(), "hook output\n")
        self.assertEqual(self.compiler_calls(), [])
        self.assert_original_checkout()

    def test_cleanup_failure_does_not_mask_bazel_build_failure(self):
        with mock.patch.dict(os.environ, {"FIXTURE_SHUTDOWN_FAILURE": "1", "FIXTURE_BAZEL_FAILURE": "1"}):
            with self.assertRaisesRegex(RuntimeError, "bazel-cold-1 failed"):
                self.invoke("--tool", "bazel")
        self.assertFalse(json.loads((self.evidence / "completion.json").read_text())["completed"])

    def test_preflight_creates_no_evidence_worktrees_or_builds(self):
        self.invoke("--preflight", "--cargo-compare-profile", "fast-dev", "--cargo-incremental", "off")
        self.assertFalse(self.evidence.exists())
        self.assertEqual(self.compiler_calls(), [])
        self.assertEqual(list(self.scratch.iterdir()), [])

    def test_missing_default_toolchain_does_not_invoke_rustup_proxy(self):
        with mock.patch.dict(os.environ, {"FIXTURE_MISSING_TOOLCHAIN": "1"}):
            with self.assertRaisesRegex(SystemExit, "not installed"):
                self.invoke("--preflight")
        self.assertFalse(self.evidence.exists())
        self.assertEqual(self.compiler_calls(), [])

    def test_mismatched_nightly_cargo_fails_before_build(self):
        with mock.patch.dict(os.environ, {"FIXTURE_STABLE_CARGO": "1"}):
            with self.assertRaisesRegex(SystemExit, "Both Cargo and rustc must report nightly"):
                self.invoke("--cargo-toolchain", "nightly-2026-10-19", "--cargo-fingerprint", "both")
        self.assertFalse(self.evidence.exists())
        self.assertEqual(self.compiler_calls(), [])

    def test_missing_tools_are_reported_before_evidence(self):
        real_which = shutil.which
        with mock.patch.object(BENCH.shutil, "which", side_effect=lambda tool: None if tool == "cargo" else real_which(tool)):
            with self.assertRaisesRegex(SystemExit, "Missing required executable.*cargo"):
                self.invoke()
        self.assertFalse(self.evidence.exists())

    def test_dirty_checkout_and_different_ancestor_config_fail_before_build(self):
        self.write("crates/core/src/patch.rs", "uncommitted change\n")
        with self.assertRaisesRegex(SystemExit, "clean, committed checkout"):
            self.invoke("--cargo-scenario", "fresh-worktree")
        self.git("checkout", "--", "crates/core/src/patch.rs")
        config = self.scratch / ".cargo/config.toml"
        config.parent.mkdir()
        config.write_text('[build]\nrustflags=["--cfg", "different"]\n')
        with self.assertRaisesRegex(SystemExit, "inherit different Cargo configuration"):
            self.invoke("--cargo-scenario", "fresh-worktree")
        self.assertFalse(self.evidence.exists())

    def test_fingerprint_arguments_require_one_recent_dated_nightly(self):
        for toolchain in ("nightly", "stable", "1.99.0", "nightly-2026-09-01", "nightly-2026-09-31"):
            with self.subTest(toolchain=toolchain), redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                BENCH.parse_args(["--preflight", "--tool", "cargo", "--cargo-fingerprint", "both",
                                  "--cargo-toolchain", toolchain])
        for extra in (["--cargo-arg=--config=build.fingerprint=\"mtime\""], ["--tool", "both"]):
            with self.subTest(extra=extra), redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                BENCH.parse_args(["--preflight", "--tool", "cargo", "--cargo-fingerprint", "both",
                                  "--cargo-toolchain", "nightly-2026-10-19", *extra])


if __name__ == "__main__":
    unittest.main()
