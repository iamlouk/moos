#!/usr/bin/env python3
"""Emit one JSONL testenv line: {"arch","qemu","qemuflags","dtb"}.

Called by the root Makefile's `testenv` rule, once per target; the
results are appended to build/testenv.json and consumed by test/lit.cfg.py
and the runners in utils/.
"""
import argparse
import json

p = argparse.ArgumentParser()
p.add_argument("arch")
p.add_argument("qemu")
p.add_argument("qemuflags")
p.add_argument("dtb")
a = p.parse_args()
print(
    json.dumps(
        {
            "arch": a.arch,
            "qemu": a.qemu,
            "qemuflags": a.qemuflags,
            "dtb": a.dtb,
        }
    )
)
