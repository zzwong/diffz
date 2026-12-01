"""Source fingerprint regression tests using disposable Git repositories."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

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
