#!/usr/bin/env python3
"""Shared helpers for the QEMU test runners in utils/."""

import os
import subprocess
import sys
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from dhallconf import load_env  # noqa: E402,F401  (dhall-first, no testenv.json)


def parse_args(argv):
    """Split runner argv into (extra qemu args, optional 9p share dir)."""
    args, share = [], None
    it = iter(argv)
    for a in it:
        if a == "-share":
            share = next(it, None)
            if share is None:
                sys.exit("-share requires a directory argument")
        else:
            args.append(a)
    return args, share


def v9p_device(arch):
    # x86_64 uses the pci variant; the other arches use mmio
    if arch == "x86_64":
        return "virtio-9p-pci,disable-legacy=on"
    return "virtio-9p-device"


def share_flags(arch, share):
    if share is None:
        return []
    return [
        "-fsdev",
        f"local,id=fsdev0,path={share},security_model=none",
        "-device",
        f"{v9p_device(arch)},fsdev=fsdev0,mount_tag=share",
    ]


LINE_GAP_S = 0.2
POLL_S = 0.05
# how long to wait for the boot marker before falling back to blind pacing
BOOT_GRACE_S = 15.0
# shell banner (shell_run) — first input line goes out only after this
BOOT_MARKER = b"moosk: shell"
# matches tests/lit.cfg.py maxIndividualTestTime; a wedged guest still fails
# at lit's timeout, so giving slow-under-load guests the full window is free
DEFAULT_BUDGET_S = 60.0


def paced_stdin(lines, delay, out_buf, out_lock, wait_marker):
    """Feed lines (each a bytes block) to the child's stdin, paced. When
    wait_marker is set, hold all input until the marker showed up in the
    child's output (or BOOT_GRACE_S elapsed, for non-shell runs)."""
    def run(w):
        try:
            if wait_marker is not None:
                grace = time.monotonic() + BOOT_GRACE_S
                while time.monotonic() < grace:
                    with out_lock:
                        if wait_marker in out_buf:
                            break
                    time.sleep(POLL_S)
            time.sleep(delay)
            for line in lines:
                w.write(line)
                w.flush()
                time.sleep(LINE_GAP_S)
        except (BrokenPipeError, ValueError, OSError):
            pass
        finally:
            try:
                w.close()
            except (BrokenPipeError, OSError):
                pass
    return run


def run_with_timeout(argv, input_lines=None, input_delay=0.5, budget=None,
                     wait_marker=BOOT_MARKER):
    """Run argv, pacing input_lines onto its stdin; stream output to ours.
    Kills the child after `budget` seconds (MOOS_QEMU_BUDGET overrides) so a
    wedged guest makes FileCheck report a plain FAIL instead of a lit
    TIMEOUT."""
    if budget is None:
        budget = float(os.environ.get("MOOS_QEMU_BUDGET", DEFAULT_BUDGET_S))
    p = subprocess.Popen(
        argv,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    out_buf = bytearray()
    out_lock = threading.Lock()

    def reader():
        while True:
            b = p.stdout.read1(65536)  # returns what's available, no fill wait
            if not b:
                break
            with out_lock:
                out_buf.extend(b)
            sys.stdout.buffer.write(b)
            sys.stdout.buffer.flush()

    reader_t = threading.Thread(target=reader, daemon=True)
    reader_t.start()
    if input_lines is not None:
        t = threading.Thread(
            target=paced_stdin(input_lines, input_delay, out_buf, out_lock,
                               wait_marker),
            args=(p.stdin,),
        )
        t.start()
    deadline = time.monotonic() + budget
    while time.monotonic() < deadline:
        if p.poll() is not None:
            break
        time.sleep(0.5)
    if p.poll() is None:
        p.terminate()
        for _ in range(20):
            if p.poll() is not None:
                break
            time.sleep(0.1)
        p.kill()
    try:
        p.wait(timeout=5)
    except subprocess.TimeoutExpired:
        p.kill()
        p.wait()
    reader_t.join()  # all child output is on our stdout before we return
    return p.returncode
