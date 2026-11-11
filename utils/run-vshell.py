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
v9p_device = qemu_util.v9p_device


def wait_log(path, pattern, tenths):
    deadline = time.monotonic() + tenths / 10
    with open(path, "rb") as f:
        while time.monotonic() < deadline:
            if pattern.encode() in f.read():
                return True
            time.sleep(0.1)
            f.seek(0)
    return False


def drive(sock_path, log, plog):
    """Wait for boot markers, pace commands, pace against guest progress."""
    deadline = time.monotonic() + 30
    while not os.path.exists(sock_path):
        if time.monotonic() > deadline:
            return
        time.sleep(0.1)
    time.sleep(0.5)

    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.connect(sock_path)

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

    threading.Thread(target=drain, daemon=True).start()

    def send(line):
        s.sendall(line.encode() + b"\n")

    # the second shell (and the 9p mount) must be up before 'run'
    if not wait_log(log, "moosk: shell", 300):
        return
    send("hello")
    if not wait_log(plog, "moosk: hello world", 100):
        return
    send(f"run /bin/{ARCH}/tests hello")
    if not wait_log(plog, "Hello from user!", 200):
        return
    send("bye")
    time.sleep(3)  # keep the socket open long enough to see the reply
    wait_log(plog, "moosk: bye", 100)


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
sock = tempfile.mktemp(prefix="moosk-vs.", suffix=".sock")
log = tempfile.NamedTemporaryFile(prefix="moosk-vshell.", delete=False).name
plog = tempfile.NamedTemporaryFile(prefix="moosk-port.", delete=False).name

cmd = (
    [env["qemu"]]
    + env["qemuflags"].split()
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
    drive(sock, log, plog)
finally:
    with open(plog, "ab") as out:
        out.write(b"\n")
    time.sleep(0.5)
    p.terminate()
    for _ in range(20):  # an unresponsive guest (hvf spin) must not hang lit
        if p.poll() is not None:
            break
        time.sleep(0.2)
    p.kill()
    p.wait()
    shutil.copyfileobj(open(log, "rb"), sys.stdout.buffer)
    shutil.copyfileobj(open(plog, "rb"), sys.stdout.buffer)
    for f in (sock, log, plog):
        if os.path.exists(f):
            os.unlink(f)
