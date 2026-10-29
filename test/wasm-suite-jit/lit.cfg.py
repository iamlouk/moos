"""lit config for the JIT-backend suite markers: same machinery as
test/wasm-suite (the format module lives there), but every marker runs
runwast.py with `--backend jit` against the native AArch64 backend.
Arm64 hosts only — on other hosts the tool has no jit backend and the
driver reports skips/failures, so enable markers only when the suite
is green there."""

import os
import sys

here = os.path.dirname(os.path.abspath(__file__))
sibling = os.path.join(os.path.dirname(here), "wasm-suite")
if sibling not in sys.path:
    sys.path.insert(0, sibling)

import wasm_suite_format  # noqa: E402

config.name = "moos :: wasm-suite-jit"
config.test_format = wasm_suite_format.WasmspecSuite()
config.suffixes = ["wast"]  # marker names mirror the core suite files

moos_root = os.path.dirname(os.path.dirname(here))
config.suite_core_dir = os.path.join(moos_root, "wasm", "wasmspec",
                                     "test", "core")
config.suite_driver = os.path.join(moos_root, "wasm", "test", "wasm",
                                   "runwast.py")
config.suite_tool = os.path.join(moos_root, "build", "wasm-host",
                                 "test-moosk-wasm")
config.suite_backend = "jit"
