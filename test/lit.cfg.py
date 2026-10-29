import os
import sys

import lit.formats

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "utils"))
from dhallconf import dtb_path, load_target, target_names  # noqa: E402

config.name = "moos"
config.test_format = lit.formats.ShTest()
config.suffixes = [".test", "wat"]
config.test_source_root = os.path.dirname(os.path.abspath(__file__))
config.test_exec_root = config.test_source_root
config.maxIndividualTestTime = 60

moos_root = os.path.dirname(config.test_source_root)
llvm_bin = os.path.join(
    os.path.dirname(moos_root), "llvm-project", "build", "rel+deb", "bin"
)

config.substitutions.append(
    ("%{FileCheck}", os.path.join(llvm_bin, "FileCheck"))
)

# Per-test 9p share: tests copy %S/fixture into their own %t dir and
# pass "-share %t.fs" to the runner scripts (utils/run_qemu.py and
# utils/run_vshell.py build the -fsdev/-device flags from it). %t does
# NOT expand inside custom substitutions, so it must appear in the RUN
# line itself.

utils = os.path.join(moos_root, "utils")
run_py = os.path.join(utils, "run_qemu.py")
vshell_py = os.path.join(utils, "run_vshell.py")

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
