#!/usr/bin/env python3
"""Shared Dhall config loading for utils/ scripts — dhall-first, no JSON.

Every consumer (config_gen.py, run_qemu.py, run_vshell.py, lit.cfg.py, tests)
loads the target configs straight from configs/<target>.dhall via the
`dhall` python package. `$(BUILD)` inside dhall strings is expanded to the
target's build dir.
"""
import glob
import os
import sys

import dhall

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CONFIGS = os.path.join(ROOT, "configs")

NON_TARGETS = {"base", "schema", "mk", "def", "dts"}


def target_names():
    names = []
    for p in glob.glob(os.path.join(CONFIGS, "*.dhall")):
        n = os.path.splitext(os.path.basename(p))[0]
        if n not in NON_TARGETS:
            names.append(n)
    return sorted(names)


def load_target(name):
    """Evaluate configs/<name>.dhall (type-checked against schema.dhall)."""
    with open(os.path.join(CONFIGS, name + ".dhall")) as f:
        return dhall.load(f)


def build_dir(name):
    return os.path.join(ROOT, "build", name)


def expand(cfg, name, s):
    return s.replace("$(BUILD)", build_dir(name))


def qemuflags(name, cfg):
    return expand(cfg, name, cfg["qemu"]["flags"])


def dtb_path(name):
    return os.path.join(build_dir(name), "moos.dtb")


def load_arch(arch):
    """Find the target whose `arch` field matches; returns (name, cfg)."""
    for n in target_names():
        cfg = load_target(n)
        if cfg["arch"] == arch:
            return n, cfg
    sys.exit(f"dhallconf: no target with arch '{arch}' in configs/")


def load_env(arch):
    """The old testenv.json line, now straight from Dhall:
    {"arch", "qemu", "qemuflags", "dtb"} for the runner scripts."""
    name, cfg = load_arch(arch)
    return {
        "arch": arch,
        "qemu": cfg["qemu"]["binary"],
        "qemuflags": qemuflags(name, cfg),
        "dtb": dtb_path(name),
    }
