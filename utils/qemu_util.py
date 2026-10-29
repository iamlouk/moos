#!/usr/bin/env python3
"""Shared helpers for the QEMU test runners in utils/."""

import json
import os
import subprocess
import sys
import threading
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TESTENV = os.path.join(ROOT, "build", "testenv.json")


def load_env(arch):
    if not os.path.exists(TESTENV):
        sys.exit(f"no testenv ({TESTENV}); run make test")
    with open(TESTENV) as f:
        for line in f:
            e = json.loads(line)
            if e["arch"] == arch:
                return e
    sys.exit(f"no testenv entry for '{arch}' (run make test)")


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


def paced_stdin(lines, delay):
    """Feed lines (each a bytes block) to a writer, paced, then passthrough
    the rest of our own stdin (lit connects it to /dev/null)."""
    def run(w):
        try:
            time.sleep(delay)
            for line in lines:
                w.write(line)
                w.flush()
                time.sleep(0.2)
        except (BrokenPipeError, ValueError):
            pass
        finally:
            try:
                w.close()
            except (BrokenPipeError, OSError):
                pass
    return run


def run_with_timeout(argv, input_lines=None, input_delay=0.5, budget=30.0):
    """Run argv, pacing input_lines onto its stdin; stream output to ours.
    Kills the child after `budget` seconds so a wedged guest makes
    FileCheck report a plain FAIL instead of a lit TIMEOUT."""
    p = subprocess.Popen(
        argv,
        stdin=subprocess.PIPE,
        stdout=sys.stdout.buffer,
        stderr=subprocess.STDOUT,
    )
    if input_lines is not None:
        t = threading.Thread(
            target=paced_stdin(input_lines, input_delay), args=(p.stdin,)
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
    return p.returncode
