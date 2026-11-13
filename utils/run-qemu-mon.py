#!/usr/bin/env python3
"""Like run-qemu.py, but also drives a QEMU monitor unix socket.

usage: run-qemu-mon.py <arch> [extra qemu args...] [-share <dir>]
         --mon <sock-path> --script <file>

The script file has one entry per line: '<wait-for> <monitor-cmd>'. When
<wait-for> appears in the guest output, <monitor-cmd> is sent to the
monitor (e.g. 'screendump %t.ppm', 'sendkey up', 'quit'). Entries are
processed in order; several may share a marker. Guest stdin lines are
paced like run-qemu.py (held until the shell banner), output streams to
stdout for FileCheck. QEMU ends on 'bye'/'poweroff' from stdin, a 'quit'
monitor cmd, or the budget.
"""
import os
import socket
import subprocess
import sys
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import importlib.util  # noqa: E402

_spec = importlib.util.spec_from_file_location(
    "qemu_util", os.path.join(os.path.dirname(os.path.abspath(__file__)), "qemu-util.py")
)
qemu_util = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(qemu_util)

BUDGET_S = 90.0
INPUT_DELAY_S = 0.5
MARKER_POLL_S = 0.25
CMD_GAP_S = 0.4


def parse_script(path):
    entries = []
    with open(path) as f:
        for line in f:
            line = line.rstrip("\n")
            if not line or line.startswith("#"):
                continue
            marker, cmd = line.split("|", 1)
            entries.append((marker, cmd))
    return entries


def main(argv):
    arch = argv[1]
    rest = argv[2:]
    mon_sock = script = None
    extra = []
    i = 0
    while i < len(rest):
        if rest[i] == "--mon":
            mon_sock = rest[i + 1]
            i += 2
        elif rest[i] == "--script":
            script = rest[i + 1]
            i += 2
        else:
            extra.append(rest[i])
            i += 1
    if not mon_sock or not script:
        sys.exit(__doc__)
    entries = parse_script(script)
    extra_qemu, share = qemu_util.parse_args(extra)
    env = qemu_util.load_env(arch)
    cmd = (
        [env["qemu"]]
        + env["qemuflags"].split()
        + extra_qemu
        + qemu_util.share_flags(arch, share)
        + ["-monitor", f"unix:{mon_sock},server=on,wait=off"]
    )

    p = subprocess.Popen(
        cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT
    )
    lines = [l.encode() + b"\n" for l in sys.stdin.read().splitlines()]

    out_lock = threading.Lock()
    out_buf = bytearray()
    dead = threading.Event()

    def reader():
        while True:
            b = p.stdout.read(1)
            if not b:
                break
            with out_lock:
                out_buf.extend(b)
            sys.stdout.buffer.write(b)
            sys.stdout.buffer.flush()
        dead.set()

    def feeder():
        # Same input pacing as run-qemu.py: qemu-util's paced_stdin holds
        # all input until the "moosk: shell" banner showed up (or
        # BOOT_GRACE_S elapsed), then feeds the lines paced.
        qemu_util.paced_stdin(lines, INPUT_DELAY_S, out_buf, out_lock,
                              qemu_util.BOOT_MARKER)(p.stdin)

    def monitor():
        s = None
        for marker, mcmd in entries:
            needle = marker.encode()
            while not dead.is_set():
                with out_lock:
                    if needle in out_buf:
                        break
                time.sleep(MARKER_POLL_S)
            if dead.is_set():
                break
            if s is None:
                for _ in range(40):  # socket appears at qemu start
                    if os.path.exists(mon_sock):
                        break
                    time.sleep(MARKER_POLL_S)
                s = socket.socket(socket.AF_UNIX)
                s.connect(mon_sock)
                s.settimeout(2.0)
                try:
                    s.recv(65536)
                except socket.timeout:
                    pass
            s.sendall(mcmd.encode() + b"\n")
            time.sleep(CMD_GAP_S)
            try:
                s.recv(65536)
            except socket.timeout:
                pass
        if s is not None:
            s.close()

    threading.Thread(target=reader, daemon=True).start()
    threading.Thread(target=feeder, daemon=True).start()
    threading.Thread(target=monitor, daemon=True).start()
    deadline = time.time() + BUDGET_S
    while p.poll() is None and time.time() < deadline:
        time.sleep(0.2)
    if p.poll() is None:
        p.kill()
    p.wait()
    sys.exit(p.returncode)


if __name__ == "__main__":
    main(sys.argv)
