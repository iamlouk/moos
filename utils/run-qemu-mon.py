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
MARKER_POLL_S = 0.05
CMD_GAP_S = 0.4


class MonitorGate:
    """Holds the next input line until the monitor script has acted on
    every marker that is already visible.

    Without this the feeder runs ahead: the guest finishes `fb flush`, the
    prompt comes back, the next line (`run-wasm ...`) goes out, and the
    scripted screendump for `fb flush ok` then captures the frame the
    NEXT command drew. The gate makes the script's ordering explicit
    instead of relying on the input pacing being slow enough."""

    def __init__(self, entries, out_buf, out_lock):
        self.entries = entries
        self.out_buf = out_buf
        self.out_lock = out_lock
        self.next = 0
        self.lock = threading.Lock()

    def advance(self, i):
        with self.lock:
            self.next = i + 1

    def caught_up(self):
        with self.lock:
            i = self.next
        if i >= len(self.entries):
            return True
        needle = self.entries[i][0].encode()
        with self.out_lock:
            return needle not in self.out_buf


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
        + env["qemuflags"]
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

    gate = MonitorGate(entries, out_buf, out_lock)

    def feeder():
        # Same input pacing as run-qemu.py: qemu-util's paced_stdin holds
        # all input until the "moosk: shell" banner showed up (or
        # BOOT_GRACE_S elapsed), then feeds the lines paced on shell
        # prompts (no fixed sleeps). The gate keeps the script's markers
        # ahead of the next command.
        qemu_util.paced_stdin(lines, out_buf, out_lock,
                              qemu_util.BOOT_MARKER, dead.is_set,
                              gate.caught_up)(p.stdin)

    def connect_monitor():
        """Connect to the monitor socket, retrying until the budget runs out.

        The socket is created by qemu at startup, but under parallel lit load
        qemu can take a while to get there; a single connect() attempt used
        to raise and kill this thread silently, which surfaced as a
        confusing FileCheck mismatch instead of a runner error."""
        deadline = time.time() + BUDGET_S
        while not dead.is_set() and time.time() < deadline:
            if os.path.exists(mon_sock):
                s = socket.socket(socket.AF_UNIX)
                try:
                    s.connect(mon_sock)
                except OSError:
                    s.close()
                else:
                    s.settimeout(2.0)
                    try:
                        s.recv(65536)  # banner
                    except socket.timeout:
                        pass
                    return s
            time.sleep(MARKER_POLL_S)
        return None

    def monitor():
        s = None
        pending_dumps = []  # screendump paths sent but not yet on disk
        try:
            for idx, (marker, mcmd) in enumerate(entries):
                needle = marker.encode()
                while not dead.is_set():
                    with out_lock:
                        if needle in out_buf:
                            break
                    time.sleep(MARKER_POLL_S)
                if dead.is_set():
                    break
                if s is None:
                    s = connect_monitor()
                    if s is None:
                        print("run-qemu-mon: could not connect to monitor "
                              f"socket {mon_sock}", file=sys.stderr)
                        break
                if mcmd.strip() == "quit":
                    # QEMU's screendump runs as a coroutine: the monitor
                    # command returns before the PPM is flushed. Wait for
                    # every pending dump to hit disk before quitting, so a
                    # loaded host cannot truncate the last screendump.
                    deadline = time.time() + 10.0
                    while pending_dumps and not dead.is_set() \
                            and time.time() < deadline:
                        if all(os.path.exists(p) and os.path.getsize(p) > 64
                               for p in pending_dumps):
                            break
                        time.sleep(MARKER_POLL_S)
                    pending_dumps.clear()
                s.sendall(mcmd.encode() + b"\n")
                if mcmd.startswith("screendump "):
                    pending_dumps.append(mcmd.split(None, 1)[1].strip())
                time.sleep(CMD_GAP_S)
                try:
                    s.recv(65536)
                except socket.timeout:
                    pass
                gate.advance(idx)
        except Exception as e:  # never die silently: the test would then fail
            print(f"run-qemu-mon: monitor thread failed: {e!r}", file=sys.stderr)
        finally:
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
