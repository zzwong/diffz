"""Exercise PUT accounting and standalone reports without opening sockets."""
import importlib.util
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

SCRIPT = Path(__file__).resolve().parents[1] / "shared-action-cache.py"
SPEC = importlib.util.spec_from_file_location("shared_cache", SCRIPT)
CACHE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(CACHE)


class PutTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        with patch.object(CACHE.ThreadingHTTPServer, "__init__", return_value=None):
            self.server = CACHE.CacheServer(self.root)
        self.handler = object.__new__(CACHE.Handler)
        self.handler.server = self.server
        self.handler.path = "/ac/" + "a" * 64
        self.handler.headers = {"Content-Length": "4"}
        self.handler.rfile = io.BytesIO(b"data")
        self.handler.wfile = io.BytesIO()
        self.handler.request_version = "HTTP/1.1"
        self.handler.command = "PUT"
        self.handler.requestline = f"PUT {self.handler.path} HTTP/1.1"

    def record(self):
        self.assertEqual(self.server.active, 0)
        record, = self.server.snapshot()
        self.assertEqual(record["method"], "PUT")
        self.assertEqual(record["path"], self.handler.path)
        self.assertGreaterEqual(record["end"], record["start"])
        return record

    def test_success_keeps_normal_shape(self):
        self.handler.do_PUT()
        self.assertEqual(self.handler.path_file().read_bytes(), b"data")
        record = self.record()
        self.assertEqual(set(record), {"method", "path", "status", "bytes", "start", "end"})
        self.assertEqual((record["status"], record["bytes"]), (200, 4))

    def test_rejection_before_tempfile(self):
        self.handler.headers.clear()
        self.handler.do_PUT()
        record = self.record()
        self.assertEqual((record["status"], record["bytes"]), (400, 0))
        self.assertNotIn("cleanup_failed", record)

    def test_truncated_upload_removes_partial_file(self):
        self.handler.headers["Content-Length"] = "5"
        with self.assertRaisesRegex(OSError, "Truncated upload"):
            self.handler.do_PUT()
        self.assertEqual(list((self.root / "ac").iterdir()), [])
        record = self.record()
        self.assertEqual((record["status"], record["bytes"]), (500, 4))
        self.assertNotIn("cleanup_failed", record)

    def test_unlink_failure_after_response_keeps_handler_and_connection_alive(self):
        with patch.object(Path, "unlink", side_effect=OSError("cleanup")):
            self.handler.do_PUT()
        self.assertTrue(self.handler.wfile.getvalue().startswith(b"HTTP/1.1 200 "))
        record = self.record()
        self.assertEqual((record["status"], record["bytes"]), (200, 4))
        self.assertTrue(record["cleanup_failed"])

        first_path = "/ac/" + "b" * 64
        second_path = "/ac/" + "c" * 64
        stream = (
            f"PUT {first_path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: 4\r\n\r\nbody"
            f"PUT {second_path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: 4\r\n\r\nnext"
        ).encode()
        handler = object.__new__(CACHE.Handler)
        handler.server = self.server
        handler.rfile = io.BytesIO(stream)
        handler.wfile = io.BytesIO()
        handler.client_address = ("127.0.0.1", 0)
        handler.close_connection = False
        with patch.object(Path, "unlink", side_effect=[OSError("cleanup"), None]):
            handler.handle_one_request()
            self.assertFalse(handler.close_connection)
            handler.handle_one_request()
        self.assertEqual((self.root / "ac" / ("b" * 64)).read_bytes(), b"body")
        self.assertEqual((self.root / "ac" / ("c" * 64)).read_bytes(), b"next")
        recent = self.server.snapshot()[-2:]
        self.assertTrue(recent[0]["cleanup_failed"])
        self.assertNotIn("cleanup_failed", recent[1])
        self.assertEqual([r["status"] for r in recent], [200, 200])

    def test_upload_error_is_preserved_when_unlink_fails(self):
        self.handler.headers["Content-Length"] = "5"
        with patch.object(Path, "unlink", side_effect=OSError("cleanup")):
            with self.assertRaisesRegex(OSError, "Truncated upload"):
                self.handler.do_PUT()
        record = self.record()
        self.assertEqual((record["status"], record["bytes"]), (500, 4))
        self.assertTrue(record["cleanup_failed"])

    def test_body_cleanup_and_finish_failures_remain_chained(self):
        self.handler.headers["Content-Length"] = "5"
        self.server.finish = Mock(side_effect=RuntimeError("finish"))
        with patch.object(Path, "unlink", side_effect=OSError("cleanup")):
            with self.assertRaisesRegex(RuntimeError, "finish") as raised:
                self.handler.do_PUT()
        self.server.finish.assert_called_once()
        record, = self.server.finish.call_args.args
        self.assertEqual(record["status"], 500)
        self.assertTrue(record["cleanup_failed"])
        self.assertEqual(str(raised.exception.__context__), "Truncated upload")


class ReportTests(unittest.TestCase):
    def test_report_is_saved_before_rejecting_failed_cleanup(self):
        with tempfile.TemporaryDirectory() as root, patch.object(CACHE, "CacheServer") as factory:
            path = Path(root) / "requests.json"
            records = [{"method": "PUT", "status": 200, "cleanup_failed": True}]
            factory.return_value.snapshot.return_value = records
            args = [str(SCRIPT), "--root", root, "--requests", str(path)]
            with patch.object(sys, "argv", args), patch("builtins.print"):
                with self.assertRaisesRegex(RuntimeError, "PUT cleanup failed"):
                    CACHE.main()
                self.assertEqual(json.loads(path.read_text()), records)
                factory.return_value.snapshot.return_value = []
                CACHE.main()
                self.assertEqual(json.loads(path.read_text()), [])


if __name__ == "__main__":
    unittest.main()
