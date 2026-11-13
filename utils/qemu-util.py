#!/usr/bin/env python3
"""Shared helpers for the QEMU test runners in utils/."""

import os
import re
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

# The shell prints "moosk:<cwd>> " immediately before it blocks in
# read_line, so the NEXT prompt means the previous line was consumed.
# Waiting for it is the flow control: the guest echoes and consumes at its
# own pace, and both the uart fifo and the rx ring drop bytes on overrun,
# so a fixed gap loses input whenever the guest is slow (parallel lit runs
# on a loaded host). PROMPT_WAIT_S bounds the wait so a command that never
# returns to the prompt still falls back to the fixed gap.
PROMPT_WAIT_S = 5.0
PROMPT_RE = re.compile(rb"moosk:[^\n>]*> ")
# a prompt whose "> " has not arrived yet: rescanned on the next poll
PROMPT_PARTIAL_RE = re.compile(rb"moosk:[^\n>]*$")


class PromptCounter:
    """Counts shell prompts in the guest output as it grows.

    Only new bytes are scanned, and a prompt that is still arriving is left
    for the next poll, so a prompt split across two reads is counted once.
    """

    def __init__(self):
        self.pos = 0
        self.count = 0

    def update(self, data):
        if len(data) > self.pos:
            self.count += len(PROMPT_RE.findall(data, self.pos))
            self.pos = len(data)
        m = PROMPT_PARTIAL_RE.search(data, max(0, self.pos - 512))
        if m:
            self.pos = m.start()
        return self.count


def _wait_for_prompt(prompts, out_buf, out_lock, seen, is_dead):
    """Wait until the guest printed a prompt newer than `seen`."""
    deadline = time.monotonic() + PROMPT_WAIT_S
    while time.monotonic() < deadline:
        if is_dead is not None and is_dead():
            return True
        with out_lock:
            if prompts.update(out_buf) > seen:
                return True
        time.sleep(POLL_S)
    return False


def _wait_for_gate(gate, is_dead):
    """Hold the next input line until `gate()` says the runner's other
    machinery (the monitor script) has caught up."""
    deadline = time.monotonic() + PROMPT_WAIT_S
    while time.monotonic() < deadline:
        if is_dead is not None and is_dead():
            return
        if gate():
            return
        time.sleep(POLL_S)


def paced_stdin(lines, delay, out_buf, out_lock, wait_marker, is_dead=None,
                gate=None):
    """Feed lines (each a bytes block) to the child's stdin, paced. When
    wait_marker is set, hold all input until the marker showed up in the
    child's output (or BOOT_GRACE_S elapsed, for non-shell runs).

    Each line is followed by a wait for the next shell prompt, so the host
    never runs ahead of the guest's input buffer. The last line is not
    waited for: it is the one that makes the guest exit. `gate`, when set,
    is polled before each line so a monitor script can act on the previous
    command's output before the next command runs."""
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
            prompts = PromptCounter()
            last = len(lines) - 1
            for i, line in enumerate(lines):
                if gate is not None:
                    _wait_for_gate(gate, is_dead)
                with out_lock:
                    seen = prompts.update(out_buf)
                w.write(line)
                w.flush()
                if i == last:
                    break
                if not _wait_for_prompt(prompts, out_buf, out_lock, seen,
                                        is_dead):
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
        # daemon: a wedged guest stops reading stdin, so the feeder can
        # block in write() forever and would otherwise keep the runner
        # alive past the budget
        t = threading.Thread(
            target=paced_stdin(input_lines, input_delay, out_buf, out_lock,
                               wait_marker, lambda: p.poll() is not None),
            args=(p.stdin,),
            daemon=True,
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
