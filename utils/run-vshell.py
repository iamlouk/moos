#!/usr/bin/env python3
"""Second-shell test runner: boots moosk with a virtconsole port on a
unique UNIX socket (no port clashes between parallel tests), drives it
with guest-reactive pacing (a command is only sent once a marker appeared
in a log), prints boot log + port log.

Replaces the old test/vshell.sh. Usage:
    run-vshell.py <arch> -share <dir> [extra qemu args...]
"""
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import importlib.util  # noqa: E402

# qemu-util.py has a hyphen (repo naming rule), so load it by path
_spec = importlib.util.spec_from_file_location(
    "qemu_util", os.path.join(os.path.dirname(os.path.abspath(__file__)), "qemu-util.py")
)
qemu_util = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(qemu_util)
load_env = qemu_util.load_env
parse_args = qemu_util.parse_args
share_flags = qemu_util.share_flags


def wait_log(path, pattern, tenths):
    """Poll the log for pattern, reading only new bytes since the last poll."""
    needle = pattern.encode()
    deadline = time.monotonic() + tenths / 10
    pos = 0
    while time.monotonic() < deadline:
        with open(path, "rb") as f:
            f.seek(pos)
            data = f.read()
            pos += len(data)
        if needle in data:
            return True
        time.sleep(0.1)
    return False


def connect(sock_path, budget_s=30.0):
    """Retry the unix socket connect until QEMU's chardev is listening."""
    deadline = time.monotonic() + budget_s
    while True:
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            s.connect(sock_path)
            return s
        except OSError:
            s.close()
            if time.monotonic() > deadline:
                return None
            time.sleep(0.1)


def drive(sock_path, log, plog):
    """Wait for boot markers, pace commands, pace against guest progress.
    Returns the port drain thread so the caller can join it after the guest
    is dead (socket close ends it) before copying the log."""
    s = connect(sock_path)
    if s is None:
        print(f"run-vshell: no virtconsole connection on {sock_path} within 30s",
              file=sys.stderr)
        return None

    # drain guest replies into the port log (flushed per chunk) so that
    # wait_log can see the markers
    def drain():
        with open(plog, "wb") as out:
            while True:
                try:
                    d = s.recv(4096)
                except OSError:
                    break
                if not d:
                    break
                out.write(d)
                out.flush()

    t = threading.Thread(target=drain, daemon=True)
    t.start()

    def send_wait(line, marker, tenths, attempts=6):
        # The port can come up after the main shell banner, and bytes sent
        # before the guest's virtio-serial driver is ready are dropped, so
        # a single send can be lost silently: resend (loud note) until the
        # reply marker shows up. All shell commands used here are idempotent.
        for a in range(1, attempts + 1):
            s.sendall(line.encode() + b"\n")
            if wait_log(plog, marker, tenths):
                return True
            print(f"run-vshell: no {marker!r} within {tenths / 10:.0f}s, "
                  f"resending {line!r} (attempt {a}/{attempts})", file=sys.stderr)
        return False

    # the second shell (and the 9p mount) must be up before 'run'
    if not wait_log(log, "moosk: shell", 300):
        print("run-vshell: the guest never printed its shell banner", file=sys.stderr)
        return None
    if not send_wait("hello", "moosk: hello world", 100):
        return t
    if not send_wait(f"run /bin/{ARCH}/tests hello", "Hello from user!", 200):
        return t
    send_wait("bye", "moosk: bye", 100)
    return t


argv = sys.argv[1:]
if not argv:
    sys.exit("run-vshell.py: arch argument missing")
ARCH = argv[0]
extra, share = parse_args(argv[1:])
if share is None:
    sys.exit("run-vshell.py: -share <dir> missing")
env = load_env(ARCH)

vsdev = (
    "virtio-serial-pci,disable-legacy=on"
    if ARCH == "x86_64"
    else "virtio-serial-device"
)
# one private dir per run: a fixed /tmp path would collide between parallel
# lit runs (and across worktrees); the socket path must NOT exist at bind time
tmpdir = tempfile.mkdtemp(prefix="moosk-vs.")
sock = os.path.join(tmpdir, "vs.sock")
log = os.path.join(tmpdir, "qemu.log")
plog = os.path.join(tmpdir, "port.log")

cmd = (
    [env["qemu"]]
    + env["qemuflags"]
    + extra
    + share_flags(ARCH, share)
    + [
        "-chardev",
        f"socket,id=vs0,path={sock},server=on,wait=on",
        "-device",
        vsdev,
        "-device",
        "virtconsole,chardev=vs0",
    ]
)

p = subprocess.Popen(cmd, stdout=open(log, "wb"), stderr=subprocess.STDOUT)
try:
    drain_t = drive(sock, log, plog)
finally:
    with open(plog, "ab") as out:
        out.write(b"\n")
    p.terminate()
    try:
        p.wait(timeout=4.0)  # an unresponsive guest (hvf spin) must not hang lit
    except subprocess.TimeoutExpired:
        p.kill()
        p.wait()
    if drain_t is not None:
        drain_t.join(timeout=2.0)  # guest dead => socket closed => drain ends
    shutil.copyfileobj(open(log, "rb"), sys.stdout.buffer)
    shutil.copyfileobj(open(plog, "rb"), sys.stdout.buffer)
    shutil.rmtree(tmpdir, ignore_errors=True)
