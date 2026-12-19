"""No display, GPU or compositor required."""
from contextlib import contextmanager
import importlib.util
import os
from pathlib import Path
import tempfile
import unittest
from unittest import mock

SPEC = importlib.util.spec_from_file_location(
    "benchmark_wayland", Path(__file__).resolve().parents[1] / "benchmark_wayland.py")
WAYLAND = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(WAYLAND)


class IsolationTests(unittest.TestCase):
    def test_private_session_ignores_inherited_displays_and_bus(self):
        calls = []

        @contextmanager
        def service(command, env, socket):
            calls.append((command, env.copy(), socket))
            yield

        inherited = dict(DISPLAY=":0", WAYLAND_DISPLAY="/user/wayland-0", WAYLAND_SOCKET="7",
                         XDG_RUNTIME_DIR="/user", DBUS_SESSION_BUS_ADDRESS="unix:path=/user/bus")
        with mock.patch.dict(os.environ, inherited), mock.patch.object(WAYLAND, "service", service):
            with WAYLAND.session() as env:
                runtime = Path(env["XDG_RUNTIME_DIR"])
                self.assertNotEqual(runtime, Path("/user"))
                self.assertEqual(runtime.stat().st_mode & 0o777, 0o700)
                self.assertEqual(env["WAYLAND_DISPLAY"], str(runtime / "bench"))
                self.assertEqual(env["DBUS_SESSION_BUS_ADDRESS"], f"unix:path={runtime}/bus")
                self.assertIn("--headless", calls[1][0])
                self.assertIn("--no-x11", calls[1][0])
                for child in [env, calls[0][1], calls[1][1]]:
                    self.assertNotIn("DISPLAY", child)
                    self.assertNotIn("WAYLAND_SOCKET", child)
                self.assertNotIn("WAYLAND_DISPLAY", calls[1][1])
            self.assertFalse(runtime.exists())

    def test_no_fallback_after_compositor_failure(self):
        with mock.patch.object(WAYLAND.subprocess, "Popen") as start:
            start.return_value.poll.return_value = 1
            with self.assertRaisesRegex(RuntimeError, "mutter"):
                with WAYLAND.service(["mutter"], {}, Path("missing")):
                    self.fail("launched without a compositor")

    def test_only_positive_graphics_counters_count(self):
        with tempfile.TemporaryDirectory() as folder:
            fd = Path(folder) / "9"
            with mock.patch.object(WAYLAND, "Path", return_value=Path(folder)):
                fd.write_text("drm-engine-gfx: 0 ns\ndrm-engine-copy: 99 ns\n")
                with self.assertRaises(RuntimeError):
                    WAYLAND.gpu_activity(1)
                fd.write_text("drm-driver:\tamdgpu\ndrm-engine-gfx:\t1234 ns\n")
                self.assertEqual(WAYLAND.gpu_activity(1)["engine_ns"], 1234)


class PortalDocTeardownTests(unittest.TestCase):
    def test_unmount_skips_absent_doc(self):
        with tempfile.TemporaryDirectory() as root:
            with mock.patch.object(WAYLAND.subprocess, "run") as run:
                WAYLAND.unmount_portal_doc(Path(root))
            run.assert_not_called()

    def test_unmount_uses_fusermount3_for_existing_doc(self):
        with tempfile.TemporaryDirectory() as root:
            doc = Path(root) / "doc"
            doc.mkdir()
            with mock.patch.object(WAYLAND.subprocess, "run") as run:
                WAYLAND.unmount_portal_doc(Path(root))
            run.assert_called_once_with(
                ["fusermount3", "-uz", str(doc)],
                check=False,
                stderr=WAYLAND.subprocess.DEVNULL,
            )

    def test_unmount_falls_back_to_fusermount(self):
        with tempfile.TemporaryDirectory() as root:
            doc = Path(root) / "doc"
            doc.mkdir()
            with mock.patch.object(WAYLAND.subprocess, "run",
                                    side_effect=[FileNotFoundError(), None]) as run:
                WAYLAND.unmount_portal_doc(Path(root))
            self.assertEqual(run.call_args_list, [
                mock.call(["fusermount3", "-uz", str(doc)], check=False,
                          stderr=WAYLAND.subprocess.DEVNULL),
                mock.call(["fusermount", "-uz", str(doc)], check=False,
                          stderr=WAYLAND.subprocess.DEVNULL),
            ])

    def test_session_unmounts_doc_before_runtime_cleanup(self):
        @contextmanager
        def service(command, env, socket):
            yield

        seen = []
        real_unmount = WAYLAND.unmount_portal_doc

        def unmount(runtime):
            seen.append((runtime, "doc" in os.listdir(runtime)))
            real_unmount(runtime)

        with mock.patch.object(WAYLAND, "service", service), \
             mock.patch.object(WAYLAND, "unmount_portal_doc", unmount), \
             mock.patch.object(WAYLAND.subprocess, "run") as run:
            with WAYLAND.session() as env:
                runtime = Path(env["XDG_RUNTIME_DIR"])
                (runtime / "doc").mkdir()
            self.assertEqual(seen, [(runtime, True)])
            run.assert_called_once_with(
                ["fusermount3", "-uz", str(runtime / "doc")],
                check=False,
                stderr=WAYLAND.subprocess.DEVNULL,
            )
            self.assertFalse(runtime.exists())

    def test_session_skips_unmount_when_doc_absent(self):
        @contextmanager
        def service(command, env, socket):
            yield

        with mock.patch.object(WAYLAND, "service", service), \
             mock.patch.object(WAYLAND.subprocess, "run") as run:
            with WAYLAND.session() as env:
                runtime = Path(env["XDG_RUNTIME_DIR"])
            self.assertFalse((runtime / "doc").exists())
        run.assert_not_called()
