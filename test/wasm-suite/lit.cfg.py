"""lit config for the wasmspec core-suite markers (see the .wast
files in this directory and the logic in wasm_suite_format.py)."""

import os
import sys

here = os.path.dirname(os.path.abspath(__file__))
if here not in sys.path:
    sys.path.insert(0, here)

import wasm_suite_format  # noqa: E402

config.name = "moos :: wasm-suite"
config.test_format = wasm_suite_format.WasmspecSuite()
config.suffixes = ["wast"]  # marker names mirror the core suite files

moos_root = os.path.dirname(os.path.dirname(here))
config.suite_core_dir = os.path.join(moos_root, "wasm", "wasmspec",
                                     "test", "core")
config.suite_driver = os.path.join(moos_root, "wasm", "test", "wasm",
                                   "runwast.py")
config.suite_tool = os.path.join(moos_root, "build", "wasm-host",
                                 "test-moosk-wasm")
