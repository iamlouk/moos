# lit configuration for the moos-wasm FileCheck test suite.
#
# Tests are `.test` files with `# RUN:` lines.
#
# Configuration (env vars, all optional):
#   MOOS_WASM_BIN  - path to the `moos-wasm` binary under test
#                    (default: $CARGO_BIN_EXE_moos-wasm, set by cargo test)
#   MOOS_LLVM_BIN  - directory containing FileCheck / not from an LLVM build
#                    (default: ../../../llvm-project/build/rel+deb/bin
#                     relative to this file)

import os

import lit.formats

config.name = "moos-wasm"
config.test_format = lit.formats.ShTest(False)
config.suffixes = [".test"]
config.test_source_root = os.path.dirname(__file__)
config.test_exec_root = config.test_source_root

here = os.path.dirname(__file__)

llvm_bin = os.environ.get(
    "MOOS_LLVM_BIN",
    os.path.normpath(os.path.join(here, "..", "..", "..", "llvm-project", "build", "rel+deb", "bin")),
)

moos_wasm_bin = os.environ.get("MOOS_WASM_BIN") or os.environ.get("CARGO_BIN_EXE_moos-wasm")
if not moos_wasm_bin:
    lit_config = getattr(config, "lit_config", None)
    if lit_config is not None:
        lit_config.fatal(
            "no moos-wasm binary: set MOOS_WASM_BIN or CARGO_BIN_EXE_moos-wasm (cargo test sets the latter)"
        )

# Put the LLVM build's bin dir on PATH so RUN lines can use bare
# `FileCheck` / `not` (LLVM convention), and also expose them as
# `%FileCheck` / `%not` substitutions.
config.environment["PATH"] = llvm_bin + os.pathsep + config.environment.get("PATH", "")

config.substitutions.append(("%moos-wasm", moos_wasm_bin))
config.substitutions.append(("%FileCheck", os.path.join(llvm_bin, "FileCheck")))
config.substitutions.append(("%not", os.path.join(llvm_bin, "not")))
