# lit configuration for the dhallrs FileCheck test suite.
#
# Tests are `.dhall` files with `-- RUN:` lines (Dhall line comments are `--`;
# `//` is the prefer operator and cannot be used for RUN lines).
#
# Configuration (env vars, all optional):
#   DHALL_BIN       - path to the `dhall` binary under test
#                     (default: $CARGO_BIN_EXE_dhall, set by cargo test)
#   DHALL_LLVM_BIN  - directory containing FileCheck / not from an LLVM build
#                     (default: ../../../../llvm-project/build/rel+deb/bin
#                      relative to this file)

import os

import lit.formats

config.name = "dhall"
config.test_format = lit.formats.ShTest(False)
config.suffixes = [".dhall"]
config.test_source_root = os.path.dirname(__file__)
config.test_exec_root = config.test_source_root
# Fixture directories (imported files, not tests themselves)
config.excludes = ["data", "*/data", "*/data/*"]

here = os.path.dirname(__file__)

llvm_bin = os.environ.get(
    "DHALL_LLVM_BIN",
    os.path.normpath(os.path.join(here, "..", "..", "..", "..", "llvm-project", "build", "rel+deb", "bin")),
)

dhall_bin = os.environ.get("DHALL_BIN") or os.environ.get("CARGO_BIN_EXE_dhall")
if not dhall_bin:
    lit_config = getattr(config, "lit_config", None)
    if lit_config is not None:
        lit_config.fatal(
            "no dhall binary: set DHALL_BIN or CARGO_BIN_EXE_dhall (cargo test sets the latter)"
        )

# Put the LLVM build's bin dir on PATH so RUN lines can use bare
# `FileCheck` / `not` (LLVM convention), and also expose them as
# `%FileCheck` / `%not` substitutions.
config.environment["PATH"] = llvm_bin + os.pathsep + config.environment.get("PATH", "")

dhall_lang = os.environ.get(
    "DHALL_LANG_DIR",
    os.path.normpath(os.path.join(here, "..", "..", "dhall-lang")),
)

config.substitutions.append(("%dhall", dhall_bin))
config.substitutions.append(("%lang", dhall_lang))
config.substitutions.append(("%FileCheck", os.path.join(llvm_bin, "FileCheck")))
config.substitutions.append(("%not", os.path.join(llvm_bin, "not")))
