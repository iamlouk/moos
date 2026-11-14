#!/usr/bin/env python3
"""Shared Dhall config loading for utils/ scripts — dhall-first, no JSON.

Every consumer (qemu-util.py, run-qemu.py, run-vshell.py, lit.cfg.py, tests)
loads the target configs from configs/variants/<variant>.dhall via the duild
binary (`make duild`, build/duild/release/duild), which evaluates the variant
file and prints its `config` record as JSON. duild is used rather than plain
dhallx because the variant files use the `duild/*` builtins.
`$(BUILD)` inside dhall strings is expanded to the target's build dir.
"""
import glob
import json
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CONFIGS = os.path.join(ROOT, "configs", "variants")
DUILD = os.path.join(ROOT, "build", "duild", "release", "duild")


def target_names():
    names = []
    for p in glob.glob(os.path.join(CONFIGS, "*.dhall")):
        n = os.path.splitext(os.path.basename(p))[0]
        names.append(n)
    return sorted(names)


def load_target(name):
    """Evaluate configs/variants/<name>.dhall (type-checked against
    schema.dhall) and return its `config` record via `duild config`."""
    if not os.path.exists(DUILD):
        sys.exit(f"dhallconf: {DUILD} not found — run `make duild` first")
    r = subprocess.run(
        [DUILD, "--root", ROOT, "config", os.path.join(CONFIGS, name + ".dhall")],
        capture_output=True, text=True,
    )
    if r.returncode != 0:
        sys.exit(f"dhallconf: duild failed on {name}: {r.stderr}")
    return json.loads(r.stdout)


def build_dir(name):
    return os.path.join(ROOT, "build", name)


def expand(name, s):
    return s.replace("$(BUILD)", build_dir(name))


def qemuflags(name, cfg):
    """The variant's QEMU argv: machine/device flags, then -smp/-m from the
    schema fields, then the image arguments (`$(BUILD)` expanded)."""
    q = cfg["qemu"]
    return (
        list(q["flags"])
        + ["-smp", str(q["smp"]), "-m", q["mem"]]
        + [expand(name, a) for a in q["kernelArgs"]]
    )


def dtb_path(name):
    return os.path.join(build_dir(name), "moos.dtb")


def load_arch(arch):
    """Find the target whose `arch` field matches; returns (name, cfg)."""
    for n in target_names():
        cfg = load_target(n)
        if cfg["arch"] == arch:
            return n, cfg
    sys.exit(f"dhallconf: no variant with arch '{arch}' in configs/variants/")


def load_env(arch):
    """The old testenv.json line, now straight from Dhall:
    {"arch", "qemu", "qemuflags", "vserialflags", "dtb"} for the runner
    scripts. `qemuflags` and `vserialflags` are argv lists, not strings."""
    name, cfg = load_arch(arch)
    return {
        "arch": arch,
        "qemu": cfg["qemu"]["binary"],
        "qemuflags": qemuflags(name, cfg),
        "vserialflags": list(cfg["qemu"]["vserialflags"]),
        "dtb": dtb_path(name),
    }
