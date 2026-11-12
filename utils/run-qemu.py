#!/usr/bin/env python3
"""moosk QEMU test runner: shell commands on stdin, one line at a time
(paced, no uart fifo overrun). Input must end with 'bye' or 'poweroff',
which makes moosk exit QEMU cleanly via the test device.

Replaces the old test/run.sh. Usage:
    run-qemu.py <arch> [extra qemu args...] [-share <dir>]

Arch config (qemu binary, flags, dtb) comes from configs/targets/*.dhall
via utils/dhallconf.py + the in-tree dhallx binary (`make dhallx`).
"""
import os
import sys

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
run_with_timeout = qemu_util.run_with_timeout
share_flags = qemu_util.share_flags

argv = sys.argv[1:]
if not argv:
    sys.exit("run-qemu.py: arch argument missing")
arch = argv[0]
env = load_env(arch)
extra, share = parse_args(argv[1:])

cmd = [env["qemu"]] + env["qemuflags"].split() + extra + share_flags(arch, share)

# bytes blocks: one per input line, paced after a short boot delay
lines = [l.encode() + b"\n" for l in sys.stdin.read().splitlines()]
sys.exit(run_with_timeout(cmd, input_lines=lines, input_delay=0.5))
