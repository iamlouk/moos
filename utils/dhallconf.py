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


def _dhall_sources():
    """Every dhall file the build reads — the freshness check for the cached
    config. Deliberately coarse: a false "stale" only costs one slow path."""
    pats = [
        os.path.join(ROOT, "duild.dhall"),
        os.path.join(ROOT, "configs", "**", "*.dhall"),
        os.path.join(ROOT, "kernel", "duild.dhall"),
        os.path.join(ROOT, "lib", "**", "duild.dhall"),
        os.path.join(ROOT, "user", "duild.dhall"),
        os.path.join(ROOT, "wasm", "duild.dhall"),
        os.path.join(ROOT, "utils", "duild", "*.dhall"),
    ]
    for p in pats:
        yield from glob.glob(p, recursive=True)


_newest_dhall = None


def _newest_dhall_mtime():
    global _newest_dhall
    if _newest_dhall is None:
        _newest_dhall = max(
            (os.path.getmtime(p) for p in _dhall_sources() if os.path.exists(p)),
            default=0.0,
        )
    return _newest_dhall


def load_target(name):
    """Return the `config` record of configs/variants/<name>.dhall.

    `duild render` writes build/<name>/config.json from the same evaluation
    that produces build.ninja, so the common path is a file read. Evaluating
    the variant costs ~15 s — dhallx typechecks and normalizes the whole build
    graph even though only `config` is wanted — and the test suite asks for the
    same config once per test, so the cache is what makes the suite usable.
    Fall back to `duild config` when the cache is missing or older than any
    dhall source (i.e. someone edited dhall without re-rendering).
    """
    cached = os.path.join(build_dir(name), "config.json")
    if not os.environ.get("MOOS_DHALLCONF_NO_CACHE"):
        try:
            if os.path.getmtime(cached) >= _newest_dhall_mtime():
                with open(cached) as f:
                    return json.load(f)
        except (OSError, ValueError):
            pass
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
