"""Exercise source fingerprints, evidence and cleanup without running a build."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, call, patch

SCRIPT = Path(__file__).resolve().parents[1] / "benchmark-shared-cache.py"
SPEC = importlib.util.spec_from_file_location("benchmark_shared_cache", SCRIPT)
BENCH = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BENCH)


class SourceFingerprintTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.git("init", "--quiet", "--template=")
        self.git("config", "--local", "core.quotePath", "true")

    def git(self, *args):
        subprocess.run(["git", *args], cwd=self.root, check=True)

    @unittest.skipUnless(os.name == "posix", "fixture uses POSIX filenames")
    def test_tracked_and_untracked_unusual_filenames(self):
        names = [
            "ordinary.txt",
            "with space.txt",
            'with"quote.txt',
            "with\\backslash.txt",
            "with\ttab.txt",
            "with\nnewline.txt",
            "with-雪.txt",
        ]
        if sys.platform == "linux":
            names.append(os.fsdecode(b"with-\xff.txt"))

        initial_bytes = b"original\x00\n"
        changed_bytes = b"changed!\x00\n"
        initial_hash = hashlib.sha256(initial_bytes).hexdigest()
        changed_hash = hashlib.sha256(changed_bytes).hexdigest()
        tracked = ["tracked-" + name for name in names]
        paths = tracked + ["untracked-" + name for name in names]
        for path in paths:
            (self.root / path).write_bytes(initial_bytes)
        self.git("add", "--", *tracked)
        expected = dict.fromkeys(paths, initial_hash)

        for quote_path in ("true", "false"):
            with self.subTest(quote_path=quote_path):
                self.git("config", "--local", "core.quotePath", quote_path)
                original = BENCH.fingerprint(self.root)
                self.assertEqual(original, expected)
                self.assertEqual(json.loads(json.dumps(original, indent=2)), expected)
                for path in paths:
                    with self.subTest(path=path):
                        source = self.root / path
                        source.write_bytes(changed_bytes)
                        try:
                            self.assertEqual(BENCH.fingerprint(self.root), {**expected, path: changed_hash})
                        finally:
                            source.write_bytes(initial_bytes)
                self.assertEqual(BENCH.fingerprint(self.root), original)

    def test_ordinary_files_and_ignored_files(self):
        self.assertEqual(BENCH.fingerprint(self.root), {})
        exclude = self.root / ".git/info/exclude"
        exclude.parent.mkdir(exist_ok=True)
        exclude.write_text("ignored.txt\n")
        for name in ("tracked.txt", "untracked.txt", "ignored.txt"):
            (self.root / name).write_bytes(b"ordinary\n")
        self.git("add", "--", "tracked.txt")
        digest = hashlib.sha256(b"ordinary\n").hexdigest()
        self.assertEqual(BENCH.fingerprint(self.root), {
            "tracked.txt": digest,
            "untracked.txt": digest,
        })


class MeasurementTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.evidence = Path(directory.name)

    def test_failed_cleanup_rejected_after_writing_both_reports(self):
        records = [{"method": "GET", "status": 404},
                   {"method": "PUT", "status": 200, "cleanup_failed": True}]
        for check in (True, False):
            for code in (0, 17):
                with self.subTest(check=check, code=code), patch("builtins.print") as output:
                    row = {"name": "sample", "exit_code": code}
                    with self.assertRaisesRegex(RuntimeError, "PUT cleanup failed"):
                        BENCH.record_measurement(self.evidence, row, records, check)
                    expected = {"name": "sample", "exit_code": code, "cleanup_failed": True}
                    self.assertEqual(json.loads(output.call_args.args[0]), expected)
                    rows = (self.evidence / "measurements.jsonl").read_text().splitlines()
                    self.assertEqual(json.loads(rows[-1]), expected)
                    requests = (self.evidence / "requests.jsonl").read_text().splitlines()
                    self.assertEqual([json.loads(line) for line in requests[-2:]],
                                     [{"sample": "sample", **r} for r in records])

    def test_normal_records_keep_existing_exit_code_policy(self):
        row = {"name": "shutdown", "exit_code": 17}
        with patch("builtins.print"):
            BENCH.record_measurement(self.evidence, row, [], check=False)
            with self.assertRaisesRegex(RuntimeError, "shutdown failed"):
                BENCH.record_measurement(self.evidence, row, [], check=True)
        self.assertNotIn("cleanup_failed", row)


class CleanupTests(unittest.TestCase):
    def setUp(self):
        self.actions = Mock()
        self.expected = [
            call.bazel("shutdown-final-one", "writer", Path("one"), "shutdown"),
            call.bazel("shutdown-final-two", "reader", Path("two"), "shutdown"),
            call.server.shutdown(), call.server.server_close(), call.thread.join(timeout=5),
            call.scratch.cleanup(), call.root.exists(), call.root.rmdir(),
        ]

    def run_trial(self, error=None):
        a = self.actions
        servers = []
        with BENCH.benchmark_cleanup(servers, a.bazel, a.server, a.thread, a.scratch, a.root):
            servers.extend([("writer", Path("one")), ("reader", Path("two"))])
            if error:
                raise error from ValueError("cause")

    def test_shutdown_uses_remaining_servers_in_order(self):
        self.run_trial()
        self.assertEqual(self.actions.mock_calls, self.expected)

    def test_every_stage_runs_after_each_individual_failure(self):
        a = self.actions
        for action in (a.bazel, a.server.shutdown, a.server.server_close, a.thread.join,
                       a.scratch.cleanup, a.root.exists):
            with self.subTest(action=action):
                a.reset_mock(side_effect=True)
                action.side_effect = [RuntimeError("failure"), None]
                with self.assertRaisesRegex(RuntimeError, "failure"):
                    self.run_trial()
                expected = self.expected[:-1] if action is a.root.exists else self.expected
                self.assertEqual(a.mock_calls, expected)

    def test_cleanup_exceptions_preserve_each_other_and_operation_cause(self):
        for operation in (None, RuntimeError("build"), KeyboardInterrupt()):
            with self.subTest(operation=operation):
                self.actions.reset_mock()
                first, second, last = OSError("bazel"), KeyboardInterrupt(), RuntimeError("scratch")
                self.actions.bazel.side_effect = [first, None]
                self.actions.server.shutdown.side_effect = second
                self.actions.scratch.cleanup.side_effect = last
                with self.assertRaises(RuntimeError) as raised:
                    self.run_trial(operation)
                self.assertEqual(self.actions.mock_calls, self.expected)
                self.assertIs(raised.exception, last)
                self.assertIs(last.__context__, second)
                self.assertIs(second.__context__, first)
                self.assertIs(first.__context__, operation)
                if operation:
                    self.assertEqual(str(operation.__cause__), "cause")

    def test_absent_root_and_best_effort_removal(self):
        self.actions.root.exists.return_value = False
        self.run_trial()
        self.assertEqual(self.actions.mock_calls, self.expected[:-1])
        self.actions.root.exists.return_value = True
        self.actions.root.rmdir.side_effect = OSError("busy")
        with self.assertRaisesRegex(RuntimeError, "build"):
            self.run_trial(RuntimeError("build"))
        self.actions.root.rmdir.assert_called_once_with()

    def test_shutdown_runs_fallback_when_measurement_setup_fails(self):
        fallback = Mock()
        for error in (TimeoutError("snapshot"), OSError("log unavailable")):
            with self.subTest(error=error):
                fallback.reset_mock()
                measured = Mock(side_effect=error)
                with self.assertRaises(type(error)) as raised:
                    BENCH.run_bazel_shutdown("shutdown-final-one", "writer", Path("one"), measured, fallback)
                self.assertIs(raised.exception, error)
                fallback.assert_called_once_with("writer", Path("one"))

    def test_shutdown_skips_fallback_after_subprocess_launched(self):
        fallback = Mock()

        def measured(_name, _root, _output, on_launch):
            on_launch()
            raise RuntimeError("post-run snapshot failed")

        with self.assertRaisesRegex(RuntimeError, "post-run snapshot failed"):
            BENCH.run_bazel_shutdown("shutdown-final-one", "writer", Path("one"), measured, fallback)
        fallback.assert_not_called()


if __name__ == "__main__":
    unittest.main()
