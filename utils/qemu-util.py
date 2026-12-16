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


POLL_S = 0.05
# how long to wait for the boot marker before falling back to prompt-only
# pacing (a loaded host can take much longer than the old 15 s to boot)
BOOT_GRACE_S = 60.0
# shell banner (shell_run) — first input line goes out only after this
BOOT_MARKER = b"moosk: shell"
# per-guest budget; tests/lit.cfg.py maxIndividualTestTime (300 s) backstops
# the whole test, so a wedged guest still fails as a plain FAIL, while a
# slow-under-load boot gets room to finish (fat32.test boots three guests
# per test, so the default must stay well under 300/3)
DEFAULT_BUDGET_S = 90.0

# The shell prints "moosk:<cwd>> " immediately before it blocks in
# read_line, so the NEXT prompt means the previous line was consumed.
# Waiting for it is the flow control: the guest echoes and consumes at its
# own pace, and both the uart fifo and the rx ring drop bytes on overrun,
# so a fixed gap loses input whenever the guest is slow (parallel lit runs
# on a loaded host). There are NO fixed pacing sleeps any more: every wait
# is a condition poll. If a prompt takes longer than PROMPT_WAIT_S to appear,
# the wait resyncs (loud note on stderr, then keeps waiting) up to
# PROMPT_RESYNC_ATTEMPTS times before giving up and sending anyway — under
# host load the prompt can be arbitrarily late, and sending on a fixed timer
# is exactly what used to lose input.
# A panicked guest is halted for good (printk.cc `panic` disables irqs and
# spins in hal_idle), so the runner ends the VM on the completed panic line
# instead of burning the whole budget: crash.test/earlycon.test exist to check
# that line and nothing can follow it.
HALT_RE = re.compile(rb"PANIC: [^\n]*\n")
# the marker is short; a partial line is rescanned from at most this far back
HALT_MAX = 256

PROMPT_WAIT_S = 5.0
PROMPT_RESYNC_ATTEMPTS = 12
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


def _wait_until(what, cond, is_dead):
    """Poll cond() until it holds, the guest is dead, or the resync attempts
    run out. Each PROMPT_WAIT_S window without progress prints a loud note on
    stderr and retries — under host load a prompt (or monitor action) can be
    arbitrarily late, and a fixed-gap fallback is what used to lose input.
    Returns True if cond()/death was seen, False if attempts ran out."""
    for attempt in range(1, PROMPT_RESYNC_ATTEMPTS + 1):
        deadline = time.monotonic() + PROMPT_WAIT_S
        while time.monotonic() < deadline:
            if is_dead is not None and is_dead():
                return True
            if cond():
                return True
            time.sleep(POLL_S)
        if is_dead is not None and is_dead():
            return True
        print(f"qemu-util: {what} not seen within {PROMPT_WAIT_S:.0f}s, resync "
              f"(attempt {attempt}/{PROMPT_RESYNC_ATTEMPTS})", file=sys.stderr)
    return False


def _wait_for_prompt(prompts, out_buf, out_lock, seen, is_dead):
    """Wait until the guest printed a prompt newer than `seen`."""
    def cond():
        with out_lock:
            return prompts.update(out_buf) > seen
    return _wait_until(f"shell prompt (seen {seen})", cond, is_dead)


def paced_stdin(lines, out_buf, out_lock, wait_marker, is_dead=None,
                gate=None):
    """Feed lines (each a bytes block) to the child's stdin, paced. When
    wait_marker is set, hold all input until the marker showed up in the
    child's output (or BOOT_GRACE_S elapsed, for non-shell runs).

    Every line — including the first — is preceded by a wait for the next
    shell prompt, so the host never runs ahead of the guest's input buffer.
    The last line is not waited for after sending: it is the one that makes
    the guest exit. `gate`, when set, is polled before each line so a
    monitor script can act on the previous command's output before the next
    command runs. All waits are condition polls with loud resync retries;
    there are no fixed sleeps."""
    def run(w):
        try:
            if wait_marker is not None:
                grace = time.monotonic() + BOOT_GRACE_S
                seen_marker = False
                while time.monotonic() < grace:
                    with out_lock:
                        if wait_marker in out_buf:
                            seen_marker = True
                            break
                    if is_dead is not None and is_dead():
                        break
                    time.sleep(POLL_S)
                if not seen_marker and (is_dead is None or not is_dead()):
                    print(f"qemu-util: boot marker {wait_marker!r} not seen "
                          f"within {BOOT_GRACE_S:.0f}s, pacing on prompts only",
                          file=sys.stderr)
            prompts = PromptCounter()
            last = len(lines) - 1
            for i, line in enumerate(lines):
                if gate is not None:
                    _wait_until("monitor gate", gate, is_dead)
                if i == 0:
                    # no fixed boot delay: hold the first line until the
                    # shell printed its first prompt (it prints right
                    # before read_line blocks, so it means "ready for input")
                    _wait_for_prompt(prompts, out_buf, out_lock, 0, is_dead)
                with out_lock:
                    seen = prompts.update(out_buf)
                w.write(line)
                w.flush()
                if i == last:
                    break
                if not _wait_for_prompt(prompts, out_buf, out_lock, seen,
                                        is_dead):
                    print("qemu-util: giving up on the prompt, sending the "
                          "next line anyway (a wedged guest is killed at the "
                          "budget)", file=sys.stderr)
        except (BrokenPipeError, ValueError, OSError):
            pass
        finally:
            try:
                w.close()
            except (BrokenPipeError, OSError):
                pass
    return run


def run_with_timeout(argv, input_lines=None, budget=None,
                     wait_marker=BOOT_MARKER):
    """Run argv, pacing input_lines onto its stdin; stream output to ours.
    Kills the child after `budget` seconds (MOOS_QEMU_BUDGET overrides) so a
    wedged guest makes FileCheck report a plain FAIL instead of a lit TIMEOUT,
    and as soon as the guest panicked (nothing can follow that line)."""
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
    halted = threading.Event()

    # only new bytes are scanned for the halt marker (a partial line is
    # rescanned from its start on the next chunk), so a huge boot log costs
    # nothing
    halt_pos = 0

    def reader():
        nonlocal halt_pos
        while True:
            b = p.stdout.read1(65536)  # returns what's available, no fill wait
            if not b:
                break
            with out_lock:
                out_buf.extend(b)
                if not halted.is_set() and HALT_RE.search(out_buf, halt_pos):
                    halted.set()
                    print("qemu-util: guest panicked and halted, ending it",
                          file=sys.stderr)
                elif not halted.is_set():
                    window = out_buf[max(0, len(out_buf) - HALT_MAX) :]
                    newline = window.rfind(b"\n")
                    halt_pos = len(out_buf) - len(window) + newline + 1
            sys.stdout.buffer.write(b)
            sys.stdout.buffer.flush()

    reader_t = threading.Thread(target=reader, daemon=True)
    reader_t.start()
    # terminate from here, not from the reader: the reader must keep draining
    # so the panic line reaches our stdout before QEMU dies
    halt_t = threading.Thread(target=lambda: halted.wait(budget + 5.0)
                              and p.terminate(), daemon=True)
    halt_t.start()
    if input_lines is not None:
        # daemon: a wedged guest stops reading stdin, so the feeder can
        # block in write() forever and would otherwise keep the runner
        # alive past the budget
        t = threading.Thread(
            target=paced_stdin(input_lines, out_buf, out_lock,
                               wait_marker, lambda: p.poll() is not None),
            args=(p.stdin,),
            daemon=True,
        )
        t.start()
    # event-driven: p.wait returns the instant the guest exits, a poll loop
    # would add up to half a second of latency to every single QEMU test
    try:
        p.wait(timeout=budget)
    except subprocess.TimeoutExpired:
        # name the cause: FileCheck then reports the missing line as the
        # failure, and this note says the guest was still running
        print(f"qemu-util: guest still running after its {budget:.0f}s budget, "
              "killing it (MOOS_QEMU_BUDGET overrides)", file=sys.stderr)
        p.terminate()
        try:
            p.wait(timeout=2.0)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()
    reader_t.join()  # all child output is on our stdout before we return
    return p.returncode
