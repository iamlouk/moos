import glob
import os
import sys

import lit.formats

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "utils"))
from dhallconf import dtb_path, load_target, target_names  # noqa: E402

config.name = "moos"
config.test_format = lit.formats.ShTest()
# .test (shell/FileCheck), .wat (kernel run-wasm tests, ;; RUN lines), .dhall
config.suffixes = [".test", ".wat", ".dhall"]
config.test_source_root = os.path.dirname(os.path.abspath(__file__))
config.test_exec_root = config.test_source_root
config.maxIndividualTestTime = 60
# 9p share fixtures + dhall import data dirs are not tests
# lit matches excludes against basenames only
config.excludes = ["fixture", "data", "cli.wat", "hello.wat"]

# FUSE mount tests need the macFUSE device node (/dev/macFUSE or, macFUSE
# 5.x system extension, /dev/macfuse*)
if os.path.exists("/dev/macFUSE") or glob.glob("/dev/macfuse*"):
    config.available_features.add("macfuse")

moos_root = os.path.dirname(config.test_source_root)
llvm_bin = os.environ.get(
    "MOOS_LLVM_BIN",
    os.path.join(os.path.dirname(moos_root), "llvm-project", "build", "rel+deb", "bin"),
)

config.environment["PATH"] = llvm_bin + os.pathsep + config.environment.get("PATH", "")

# FileCheck / not, both substitution spellings (%FileCheck and %{FileCheck})
for sub in ("%FileCheck", "%{FileCheck}"):
    config.substitutions.append((sub, os.path.join(llvm_bin, "FileCheck")))
for sub in ("%not", "%{not}"):
    config.substitutions.append((sub, os.path.join(llvm_bin, "not")))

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

# Host CLI tools of the Rust crates (wasm/, dhallx/, lib/fs/). Exported by
# `make test` (MOOS_WASM_BIN, DHALL_BIN, FAT32_BIN); the per-crate
# `cargo test` lit drivers set them from CARGO_BIN_EXE_*. Fall back to the
# root Makefile's build locations so a missing binary fails only the tests
# that actually use it.
crate_bins = [
    ("moos-wasm", "MOOS_WASM_BIN", os.path.join(moos_root, "build", "wasm", "debug", "moos-wasm")),
    ("dhall", "DHALL_BIN", os.path.join(moos_root, "build", "dhallx", "debug", "dhall")),
    ("fs", "FAT32_BIN", os.path.join(moos_root, "build", "fs", "debug", "moos-fs")),
]
for sub, env, default in crate_bins:
    bin_path = os.environ.get(env, default)
    config.substitutions.append(("%" + sub, bin_path))
    config.substitutions.append(("%{" + sub + "}", bin_path))

# dhall-lang checkout used by the dhallx tests (%lang substitution + env)
dhall_lang = os.path.join(moos_root, "dhallx", "dhall-lang")
config.substitutions.append(("%lang", dhall_lang))
config.environment.setdefault("DHALL_LANG_DIR", dhall_lang)
