#!/usr/bin/env python3
"""Report where dhallx is a superset of the reference `dhall`.

dhallx deliberately accepts some programs the standard rejects, so the
dhall-lang `failure/unit` suites are NOT a conformance gate here. This script
is a report, not a test: it is not wired into lit, `make check` or `make test`,
and it always exits 0. Run it by hand after touching the parser or the
typechecker to see whether the divergence moved.

The one direction that IS a bug for a superset — rejecting a program the
reference accepts — is covered by the success suites in lit and by the
differential harness, not here.

Usage: python3 tests/dhallx/divergence.py [path-to-dhall-binary]
"""

import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.normpath(os.path.join(HERE, "..", ".."))
DHALL_LANG = os.environ.get("DHALL_LANG_DIR", os.path.join(REPO, "dhallx", "dhall-lang"))
BIN = sys.argv[1] if len(sys.argv) > 1 else os.environ.get(
    "DHALL_BIN", os.path.join(REPO, "build", "dhallx", "debug", "dhall")
)

# (suite, flags) — the mode each failure suite is meant to be checked in
SUITES = [
    ("type-inference/failure/unit", ["--check"]),
    ("parser/failure/unit", ["--parse"]),
    ("import/failure/unit", ["--normalize"]),
]


def import_env():
    """The environment dhall-lang's import tests expect (see its README)."""
    env = dict(os.environ)
    env["DHALL_TEST_VAR"] = "6 * 7"
    env.pop("DHALL_TEST_UNSET", None)
    env["HOME"] = os.path.join(DHALL_LANG, "tests", "import", "home")
    return env


def main():
    if not os.path.isdir(os.path.join(DHALL_LANG, "tests")):
        sys.exit("dhall-lang tests not found at %s (set DHALL_LANG_DIR)" % DHALL_LANG)
    env = import_env()
    total = 0
    accepted = 0
    for suite, flags in SUITES:
        d = os.path.join(DHALL_LANG, "tests", suite)
        if not os.path.isdir(d):
            continue
        names = sorted(fn[:-6] for fn in os.listdir(d) if fn.endswith(".dhall"))
        hits = []
        for name in names:
            path = os.path.join(d, name + ".dhall")
            rc = subprocess.run([BIN, *flags, path], capture_output=True, env=env).returncode
            if rc == 0:
                hits.append(name)
        total += len(names)
        accepted += len(hits)
        print("%s: %d/%d accepted" % (suite, len(hits), len(names)))
        for name in hits:
            print("  %s" % name)
    print("\n%d/%d failure-suite files accepted (superset divergence)" % (accepted, total))


if __name__ == "__main__":
    main()
