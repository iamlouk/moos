import glob
import os
import shutil
import sys

import lit.formats

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "utils"))
from dhallconf import dtb_path, load_target, target_names  # noqa: E402

config.name = "moos"
config.test_format = lit.formats.ShTest()


# Duplicate-discovery trap: lit does NOT dedupe inputs — passing a test file
# AND a directory that contains it (llvm-lit tests/kernel/kbd.test
# tests/kernel/) discovers the test twice, two workers race on the same %t
# paths, and `rm -rf %t.fs` fails with ENOENT/EPERM, which looks exactly like
# a flake. Fail loudly at config load instead.
def _check_duplicate_inputs():
    inputs = [
        os.path.realpath(a)
        for a in sys.argv[1:]
        if not a.startswith("-") and os.path.exists(a)
    ]
    for i, a in enumerate(inputs):
        for b in inputs[i + 1:]:
            if a == b or a.startswith(b + os.sep):
                lit_config.fatal(
                    f"lit inputs {a!r} and {b!r} overlap: lit discovers a test "
                    "twice when a file and its directory are both passed — "
                    "pass either the directory or the file, never both"
                )


_check_duplicate_inputs()
# .test (shell/FileCheck), .wat (kernel run-wasm tests, ;; RUN lines), .dhall
# .cc: header tests under tests/moosk/ — the file IS the test, its RUN line
# compiles it for the host and runs it, so moosk.hh gets real asserts
# instead of a guest round trip. Nothing else under tests/ is a .cc.
config.suffixes = [".test", ".wat", ".dhall", ".cc"]
config.test_source_root = os.path.dirname(os.path.abspath(__file__))
config.test_exec_root = config.test_source_root
# A backstop, not the real limit: utils/qemu-util.py kills a wedged guest
# after MOOS_QEMU_BUDGET (90 s) so FileCheck reports a plain FAIL. This has
# to sit above the worst case of a test that boots several guests in
# sequence — crash.test runs three legs at 8 s panic budget each and
# longpath.test paces ~200 shell commands, so a tight per-test timeout
# would flake under parallel load.
config.maxIndividualTestTime = 300
# 9p share fixtures + dhall import data dirs are not tests
# lit matches excludes against basenames only
config.excludes = ["fixture", "fixtures", "data", "Output", "cli.wat", "hello.wat", "args.wat", "wasi-fs.wat", "wasi-seek.wat"]

moos_root = os.path.dirname(config.test_source_root)

# FUSE mount tests need a WORKING macFUSE, not just the device node: on
# macOS 26+ macFUSE 5.x is a FSKit extension and /dev/macfuse* exists as soon
# as the pkg is installed, but mounts fail until the extension is enabled AND
# the FSKit daemons reloaded (reboot / killall cfprefsd fskitd). So probe with
# a real mount via the fs CLI when its binary is available. MOOS_MACFUSE=1
# forces the feature on; old kext-era /dev/macFUSE counts directly.
# Returns (works, reason): every skip prints its reason, so a `REQUIRES:
# macfuse` test can never be reported UNSUPPORTED for an unexpected cause
# (a missing binary, a crashed mount) without saying so.
def macfuse_works():
    if os.environ.get("MOOS_MACFUSE"):
        return True, "MOOS_MACFUSE=1"
    if os.path.exists("/dev/macFUSE"):
        return True, "kext-era /dev/macFUSE"
    if not glob.glob("/dev/macfuse*"):
        return False, "macFUSE not installed"
    bin_path = os.environ.get("FAT32_BIN") or os.path.join(
        moos_root, "build", "host", "fs", "debug", "moos-fs"
    )
    if not os.path.exists(bin_path):
        return False, "no fs CLI at " + bin_path + " (run `make host`)"
    import subprocess
    import tempfile
    import time

    with tempfile.TemporaryDirectory() as d:
        img = os.path.join(d, "probe.img")
        mnt = os.path.join(d, "mnt")
        os.mkdir(mnt)
        try:
            subprocess.run(
                [bin_path, "mkfs", img, "64"], check=True, capture_output=True, timeout=30
            )
            proc = subprocess.Popen(
                [bin_path, "mount", img, mnt],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            try:
                for _ in range(50):  # up to 10 s
                    if os.path.ismount(mnt):
                        return True, "mounted via " + bin_path
                    if proc.poll() is not None:
                        return False, "macFUSE installed but the mount failed (FSKit daemons?)"
                    time.sleep(0.2)
                return False, "macFUSE mount timed out (FSKit daemons?)"
            finally:
                subprocess.run(["umount", mnt], capture_output=True)
                try:
                    proc.wait(timeout=10)
                except Exception:
                    proc.kill()
        except Exception as e:
            return False, "macFUSE probe raised {}: {}".format(type(e).__name__, e)

_macfuse, _macfuse_why = macfuse_works()
if _macfuse:
    config.available_features.add("macfuse")
else:
    lit_config.note("macfuse feature off: " + _macfuse_why)

# e2fsprogs for ext2 cross-checks (e2fsck on our images, mke2fs/debugfs-made
# images read by our driver). Homebrew installs it under
# /opt/homebrew/opt/e2fsprogs/sbin which is NOT on PATH, so probe there too.
e2fsck = shutil.which("e2fsck") or next(
    (p for p in ("/opt/homebrew/opt/e2fsprogs/sbin/e2fsck", "/usr/local/sbin/e2fsck") if os.path.exists(p)),
    None,
)
if not e2fsck:
    lit_config.note(
        "e2fsprogs feature off: no e2fsck on PATH or in /opt/homebrew/opt/e2fsprogs/sbin"
    )
if e2fsck:
    config.available_features.add("e2fsprogs")
    e2fsprogs_sbin = os.path.dirname(e2fsck)
    for tool in ("e2fsck", "mke2fs", "debugfs"):
        config.substitutions.append(("%{" + tool + "}", os.path.join(e2fsprogs_sbin, tool)))
llvm_bin = os.environ.get(
    "MOOS_LLVM_BIN",
    os.path.join(os.path.dirname(moos_root), "llvm-project", "build", "rel+deb", "bin"),
)

config.environment["PATH"] = llvm_bin + os.pathsep + config.environment.get("PATH", "")

# FileCheck / not, both substitution spellings (%FileCheck and %{FileCheck}).
# A missing one fails every test with "command not found", which hides the real
# cause, so refuse to run instead.
for tool in ("FileCheck", "not"):
    path = os.path.join(llvm_bin, tool)
    if not os.path.exists(path):
        lit_config.fatal(
            "{} not found at {} (set MOOS_LLVM_BIN to the LLVM build's bin/)"
            .format(tool, path)
        )
    for sub in ("%" + tool, "%{" + tool + "}"):
        config.substitutions.append((sub, path))

# Per-test 9p share: tests copy %S/../fixture into their own %t dir and
# pass "-share %t.fs" to the runner scripts (utils/run-qemu.py and
# utils/run-vshell.py build the -fsdev/-device flags from it). %t does
# NOT expand inside custom substitutions, so it must appear in the RUN
# line itself.

utils = os.path.join(moos_root, "utils")
run_py = os.path.join(utils, "run-qemu.py")
vshell_py = os.path.join(utils, "run-vshell.py")

# one feature + substitution pair per arch in configs/*.dhall
# (%{qemu-<arch>}, %{vshell-<arch>}, %{dtb-<arch>})
for name in target_names():
    arch = load_target(name)["arch"]
    config.available_features.add(arch)
    if arch == "arm64":
        # arm64 user mode works on hvf (per-task aspace + tlb flush
        # on every ttbr0 change); user tests share the arm64 legs
        config.available_features.add("arm64-user")
    config.substitutions.append(("%{qemu-" + arch + "}", run_py + " " + arch))
    config.substitutions.append(("%{vshell-" + arch + "}", vshell_py + " " + arch))
    config.substitutions.append(("%{dtb-" + arch + "}", dtb_path(name)))

# Host CLI tools of the Rust crates (wasm/, dhallx/, lib/fs/). Exported by the
# duild `test-lit` target (MOOS_WASM_BIN, DHALL_BIN, FAT32_BIN); the per-crate
# `cargo test` lit drivers set them from CARGO_BIN_EXE_*. Fall back to the
# build locations so a missing binary fails only the tests that actually use
# it. A relative value is resolved against the repo root, because duild spells
# them repo-relative and lit runs each test from its own directory.
#
# duild is the exception to the `<crate>/debug/<bin>` shape: the Makefile
# bootstraps it as build/duild/release/duild, so its fallback lists both (a
# `cargo test` run of the crate is what leaves a debug build behind).
def _bin_candidates(*rel):
    return [os.path.join(moos_root, *parts) for parts in rel]


crate_bins = [
    (
        "moos-wasm",
        "MOOS_WASM_BIN",
        _bin_candidates(("build", "host", "wasm", "debug", "moos-wasm")),
    ),
    ("dhall", "DHALL_BIN", _bin_candidates(("build", "dhallx", "debug", "dhall"))),
    ("fs", "FAT32_BIN", _bin_candidates(("build", "host", "fs", "debug", "moos-fs"))),
    (
        "duild",
        "DUILD_BIN",
        _bin_candidates(
            ("build", "duild", "release", "duild"), ("build", "duild", "debug", "duild")
        ),
    ),
    (
        "moos-host",
        "MOOS_HOST_BIN",
        _bin_candidates(("build", "host", "host", "debug", "moos-host")),
    ),
]
for sub, env, defaults in crate_bins:
    # An explicit env path wins and is not second-guessed: a wrong value there
    # is duild's bug, not something to paper over with a fallback.
    chosen = os.environ.get(env)
    candidates = [chosen] if chosen else defaults
    bin_path = None
    for cand in candidates:
        full = cand if os.path.isabs(cand) else os.path.join(moos_root, cand)
        if os.path.exists(full):
            bin_path = full
            break
    if bin_path is None:
        bin_path = candidates[0]
        if not os.path.isabs(bin_path):
            bin_path = os.path.join(moos_root, bin_path)
        lit_config.note(
            "{} binary missing: tried {} ({}); only the tests that need it will fail"
            .format(sub, " and ".join(os.path.relpath(c, moos_root) for c in candidates), env)
        )
    config.substitutions.append(("%" + sub, bin_path))
    config.substitutions.append(("%{" + sub + "}", bin_path))

# Host C++ compiler for the tests/moosk header tests. `make test` exports
# the same clang the kernel is built with; standalone lit runs fall back to
# whatever clang++ is on PATH. It must be the clang++ spelling: the driver
# picks C++ mode (and links libc++) from argv[0], so plain `clang` leaves
# operator new undefined.
host_cxx = os.environ.get("MOOS_HOST_CXX") or shutil.which("clang++")
if not host_cxx:
    lit_config.note(
        "MOOS_HOST_CXX unset and no clang++ on PATH: the tests/moosk header tests "
        "cannot compile"
    )
    host_cxx = "clang++"
config.substitutions.append(("%{hostcxx}", host_cxx))
config.substitutions.append(("%{mooskinc}", os.path.join(moos_root, "lib", "moosk")))
# -O2, not -O0: the header is inline code, and the optimizer is what turns
# its UB (aliasing, uninitialised reads, lifetime) into a visible failure.
config.substitutions.append(
    ("%{hostcxxflags}", "-std=c++23 -O2 -DMOOSK_NATIVE -Wall -Wextra -Werror")
)

# dhall-lang checkout used by the dhallx tests (%lang substitution + env)
dhall_lang = os.path.join(moos_root, "dhallx", "dhall-lang")
config.substitutions.append(("%lang", dhall_lang))
config.environment.setdefault("DHALL_LANG_DIR", dhall_lang)
