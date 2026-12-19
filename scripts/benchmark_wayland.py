"""Run Linux desktop measurements on a disposable, GPU-backed Wayland display."""
from contextlib import contextmanager
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile
import time

MONITOR = "1920x1080@60"


@contextmanager
def service(command, env, socket):
    proc = subprocess.Popen(command, env=env, start_new_session=True)
    try:
        deadline = time.monotonic() + 15
        while proc.poll() is None:
            if socket.is_socket():
                yield
                return
            if time.monotonic() >= deadline:
                break
            time.sleep(0.05)
        raise RuntimeError(f"{command[0]} failed to start the private benchmark session")
    finally:
        if proc.poll() is None:
            os.killpg(proc.pid, signal.SIGTERM)
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait()


@contextmanager
def session():
    with tempfile.TemporaryDirectory(prefix="diffz-wayland-") as root:
        runtime = Path(root).resolve()
        bus = runtime / "bus"
        display = runtime / "bench"
        env = os.environ.copy()
        for key in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "XAUTHORITY",
                    "XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID", "DBUS_STARTER_ADDRESS",
                    "DBUS_STARTER_BUS_TYPE", "XDG_SESSION_ID"):
            env.pop(key, None)
        address = f"unix:path={bus}"
        env.update(XDG_RUNTIME_DIR=str(runtime), XDG_SESSION_TYPE="wayland",
                   DBUS_SESSION_BUS_ADDRESS=address, GIO_USE_VFS="local")
        try:
            with service(["dbus-daemon", "--session", "--nofork", "--address=" + address], env, bus):
                with service(["mutter", "--headless", "--wayland", "--no-x11",
                              "--virtual-monitor", MONITOR, "--wayland-display", display.name],
                             env, display):
                    # Absolute socket path. A dead compositor cannot redirect a client to wayland-0.
                    yield dict(env, WAYLAND_DISPLAY=str(display))
        finally:
            unmount_portal_doc(runtime)


def unmount_portal_doc(runtime):
    """Best-effort unmount of a stale xdg-document-portal FUSE mount."""
    # A disconnected FUSE mount fails stat() with ENOTCONN, so list instead of exists().
    if "doc" not in os.listdir(runtime):
        return
    path = str(runtime / "doc")
    for tool in ("fusermount3", "fusermount"):
        try:
            subprocess.run([tool, "-uz", path], check=False, stderr=subprocess.DEVNULL)
            return
        except FileNotFoundError:
            continue
        except OSError:
            return


def gpu_activity(pid):
    """Require actual graphics work by the measured client, independent of Mutter."""
    for fd in Path(f"/proc/{pid}/fdinfo").iterdir():
        try:
            text = fd.read_text()
        except OSError:
            continue
        for name, ns in re.findall(r"^drm-engine-(gfx|render|graphics|3d):\s+(\d+) ns$", text, re.M | re.I):
            if int(ns):
                fields = dict(line.split(":\t", 1) for line in text.splitlines() if ":\t" in line)
                return {"driver": fields.get("drm-driver"), "device": fields.get("drm-pdev"),
                        "engine": name, "engine_ns": int(ns)}
    raise RuntimeError("no hardware graphics activity in diffz DRM fdinfo")
