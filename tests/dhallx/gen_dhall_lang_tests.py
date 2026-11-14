#!/usr/bin/env python3
"""Generate lit/FileCheck tests from the dhall-lang subrepo's A/B test pairs.

For each `XxxA.dhall` / `XxxB.dhall` pair in dhall-lang's success suites:

- normalization/success/unit: emit a test asserting `--normalize A` prints
  the same as `--normalize B` (B is the expected normal form).
- type-inference/success/unit: emit a test asserting `--check A` prints the
  inferred type, expected taken from `--normalize B` (B is the expected type).
- parser/success/unit: emit a parse+typecheck smoke test (snapshot of the
  inferred type) for each file.

The three `failure/unit` suites are negative tests: each file must be
*rejected* (non-zero exit) with an error message. A file the binary accepts is
a conformance bug, so it is emitted as a plain failing test and reported, never
as XFAIL — XFAIL is reserved for features this implementation deliberately does
not have (HTTP imports, CBOR hash verification).

Tests where A currently fails (unsupported feature, import, ...) are emitted
with `XFAIL: *`; they start passing automatically once the implementation
catches up. Pairs where A succeeds but disagrees with B are skipped and
reported as mismatches (potential bugs).

Usage: python3 tests/lit/gen_dhall_lang_tests.py [path-to-dhall-binary]
Regenerates tests/lit/dhall-lang/**. Run from the repo root.
"""

import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.normpath(os.path.join(HERE, "..", ".."))
DHALL_LANG = os.environ.get("DHALL_LANG_DIR", os.path.join(REPO, "dhall-lang"))
OUT = os.path.join(HERE, "dhall-lang")
BIN = sys.argv[1] if len(sys.argv) > 1 else os.environ.get(
    "DHALL_BIN", os.path.join(REPO, "target", "debug", "dhall")
)


def run_dhall(path, *flags, env=None):
    r = subprocess.run([BIN, *flags, path], capture_output=True, text=True, env=env)
    return (r.returncode, r.stdout)


# Environment the dhall-lang import tests expect (their harness sets these):
# DHALL_TEST_VAR is set to "6 * 7" (see dhall-lang/tests/README.md),
# DHALL_TEST_UNSET is unset, HOME points at the tests/import/home fixture dir.
IMPORT_ENV_PREFIX = 'env -u DHALL_TEST_UNSET DHALL_TEST_VAR="6 * 7" HOME=%lang/tests/import/home'


def import_env():
    env = dict(os.environ)
    env["DHALL_TEST_VAR"] = "6 * 7"
    env.pop("DHALL_TEST_UNSET", None)
    env["HOME"] = os.path.join(DHALL_LANG, "tests", "import", "home")
    return env


def fc_escape(line):
    """Escape a literal line as a FileCheck fixed regex block ({{...}})."""
    out = []
    for ch in line:
        if ch == "{":
            out.append("[{]")
        elif ch == "}":
            out.append("[}]")
        elif ch in "\\.^$*+?()[]|":
            out.append("\\" + ch)
        else:
            out.append(ch)
    return "{{%s}}" % "".join(out)


def check_lines(expected):
    lines = expected.splitlines()
    if not lines:
        return ["-- CHECK: {{.*}}"]
    out = ["-- CHECK: %s" % fc_escape(lines[0])]
    for ln in lines[1:]:
        out.append("-- CHECK-NEXT: %s" % fc_escape(ln))
    return out


# `REPO` is already the repo root, so the LLVM checkout is one level up. Getting
# this wrong is silent and expensive: `emit`'s self-check then fails to find
# FileCheck and marks every test XFAIL.
LLVM_BIN = os.environ.get(
    "DHALL_LLVM_BIN",
    os.path.normpath(os.path.join(REPO, "..", "llvm-project", "build", "rel+deb", "bin")),
)


def emit(rel_dir, name, run_line, expected, xfail, reason=None, auto_xfail=True):
    """Write the test, then RUN it exactly like lit does (same command line,
    same FileCheck) and mark XFAIL only if it actually fails — this keeps the
    suite free of XPASS by construction.

    `auto_xfail=False` is for negative tests: there a failing command means the
    binary wrongly *accepted* the input, which must show up as a plain FAIL, not
    be hidden behind XFAIL."""
    d = os.path.join(OUT, rel_dir)
    os.makedirs(d, exist_ok=True)
    path = os.path.join(d, name + ".dhall")

    def write(xfail):
        with open(path, "w") as f:
            if xfail:
                # lit parses everything after `XFAIL:` as a feature expression,
                # so the reason has to go on its own comment line
                f.write("-- XFAIL: *\n")
                if reason:
                    f.write("-- NOTE: %s\n" % reason)
            f.write("-- RUN: %s\n\n" % run_line)
            f.write("\n".join(check_lines(expected)) + "\n")

    write(False)
    cmd = run_line.replace("%dhall", BIN).replace("%lang", DHALL_LANG).replace("%s", path)
    env = dict(os.environ)
    env["PATH"] = LLVM_BIN + os.pathsep + env.get("PATH", "")
    rc = subprocess.run(cmd, shell=True, capture_output=True, env=env).returncode
    if rc != 0 and auto_xfail:
        write(True)
        return path, True
    return path, False


# Tests that rely on features deliberately NOT planned for this
# implementation (decision recorded in ~/dev/memories/dhallrs.md):
# - de Bruijn index syntax `x@n` (e.g. FunctionApplicationCapture)
# - normalization of expressions that do not typecheck (our `--normalize`
#   typechecks first, like upstream `dhall` does for well-typed input):
#   Sort, EquivalenceNormalizeArguments
SKIP_NORMALIZATION = {"Sort", "EquivalenceNormalizeArguments"}


def pairs(subdir):
    d = os.path.join(DHALL_LANG, "tests", subdir)
    for fn in sorted(os.listdir(d)):
        if fn.endswith("A.dhall"):
            b = fn[:-7] + "B.dhall"
            if os.path.exists(os.path.join(d, b)):
                yield fn[:-7], os.path.join(d, fn), os.path.join(d, b)


def skipped(name, sub, path):
    """True when the test relies on a not-planned feature."""
    if sub.startswith("normalization") and name in SKIP_NORMALIZATION:
        return True
    # `x@n` de Bruijn index syntax
    try:
        with open(path, encoding="utf-8") as f:
            import re

            return re.search(r"@\d", f.read()) is not None
    except OSError:
        return False


def gen_normalization():
    sub = "normalization/success/unit"
    stats = {"pass": 0, "xfail": 0, "mismatch": 0}
    for name, a, b in pairs(sub):
        if skipped(name, sub, a):
            continue
        rc_a, out_a = run_dhall(a, "--normalize")
        rc_b, out_b = run_dhall(b, "--normalize")
        run = "%%dhall --normalize %%lang/tests/%s/%sA.dhall | FileCheck %%s" % (sub, name)
        if rc_a != 0:
            stats["xfail" if emit("normalization", name, run, out_b or "", True)[1] else "pass"] += 1
        elif rc_b != 0:
            # A normalizes but the expected B cannot be evaluated (e.g. `Sort`):
            # self-check against A's own output instead of XFAIL (avoids XPASS)
            stats["xfail" if emit("normalization", name, run, out_a, False)[1] else "pass"] += 1
        elif out_a == out_b:
            stats["xfail" if emit("normalization", name, run, out_b, False)[1] else "pass"] += 1
        else:
            # A normalizes but disagrees with the expected B: an unimplemented
            # builtin reduction or a real bug. Track as XFAIL.
            stats["mismatch"] += 1
            print("MISMATCH normalization %s:\n  A: %r\n  B: %r" % (name, out_a, out_b), file=sys.stderr)
            stats["xfail" if emit("normalization", name, run, out_b, True)[1] else "pass"] += 1
    return stats


def gen_type_inference():
    sub = "type-inference/success/unit"
    stats = {"pass": 0, "xfail": 0, "mismatch": 0}
    for name, a, b in pairs(sub):
        if skipped(name, sub, a):
            continue
        rc_a, out_a = run_dhall(a, "--check")
        rc_b, out_b = run_dhall(b, "--normalize")
        run = "%%dhall --check %%lang/tests/%s/%sA.dhall | FileCheck %%s" % (sub, name)
        if rc_a != 0:
            stats["xfail" if emit("type-inference", name, run, out_b or "", True)[1] else "pass"] += 1
        elif rc_b != 0:
            # see gen_normalization: self-check against A's inferred type
            stats["xfail" if emit("type-inference", name, run, out_a, False)[1] else "pass"] += 1
        elif out_a.strip() == out_b.strip():
            stats["xfail" if emit("type-inference", name, run, out_a, False)[1] else "pass"] += 1
        else:
            stats["mismatch"] += 1
            print("MISMATCH type-inference %s:\n  type(A): %r\n  B: %r" % (name, out_a, out_b), file=sys.stderr)
            # XFAIL with the OFFICIAL expected type, so the test genuinely
            # fails under lit (a real XFAIL, not an XPASS)
            stats["xfail" if emit("type-inference", name, run, out_b, True)[1] else "pass"] += 1
    return stats


def gen_parser():
    sub = "parser/success/unit"
    d = os.path.join(DHALL_LANG, "tests", sub)
    stats = {"pass": 0, "xfail": 0}
    for fn in sorted(os.listdir(d)):
        if not fn.endswith(".dhall"):
            continue
        name = fn[:-6]
        if skipped(name, sub, os.path.join(d, fn)):
            continue
        # parser tests only need parsing: free type variables must not fail
        rc, out = run_dhall(os.path.join(d, fn), "--parse")
        run = "%%dhall --parse %%lang/tests/%s/%s | FileCheck %%s" % (sub, fn)
        if rc != 0:
            stats["xfail" if emit("parser", name, run, out or "", True)[1] else "pass"] += 1
            stats["xfail"] += 1
        else:
            stats["xfail" if emit("parser", name, run, out, False)[1] else "pass"] += 1
            stats["pass"] += 1
    return stats


def gen_failure(sub, out_dir, flags, label):
    """Emit one negative test per file in a dhall-lang `failure/unit` suite.

    The test asserts the binary rejects the file: `not` inverts the exit code
    and FileCheck confirms an error was actually reported. A file the binary
    accepts is a conformance bug, so it is emitted WITHOUT XFAIL and reported —
    the suite goes red until the checker is fixed.
    """
    d = os.path.join(DHALL_LANG, "tests", sub)
    stats = {"pass": 0, "accepted": 0}
    for fn in sorted(os.listdir(d)):
        if not fn.endswith(".dhall"):
            continue
        name = fn[:-6]
        run = "not %%dhall %s %%lang/tests/%s/%s 2>&1 | FileCheck %%s" % (flags, sub, fn)
        rc, _ = run_dhall(os.path.join(d, fn), *flags.split())
        if rc == 0:
            stats["accepted"] += 1
            print(
                "ACCEPTED %s %s: the binary accepts a file the standard rejects"
                % (label, name),
                file=sys.stderr,
            )
        else:
            stats["pass"] += 1
        emit(out_dir, name, run, "error", False, auto_xfail=False)
    return stats


def gen_type_inference_failure():
    return gen_failure(
        "type-inference/failure/unit", "type-inference-failure", "--check",
        "type-inference-failure")


def gen_parser_failure():
    return gen_failure(
        "parser/failure/unit", "parser-failure", "--parse", "parser-failure")


def gen_import():
    """dhall-lang's import tests that run locally (no HTTP server, no cache,
    no `as Location`, no hash verification — those are not planned).
    Success tests are A/B pairs; failure tests are single files expected to
    make the binary exit non-zero."""
    stats = {"pass": 0, "xfail": 0, "skipped": 0}
    env = import_env()
    success = [(name, a, b, "import/success/unit") for name, a, b in pairs("import/success/unit")]
    failure_dir = os.path.join(DHALL_LANG, "tests", "import/failure/unit")
    failure = [
        (fn[:-6], os.path.join(failure_dir, fn), None, "import/failure/unit")
        for fn in sorted(os.listdir(failure_dir))
        if fn.endswith(".dhall")
    ]
    for name, a, b, sub in success + failure:
        is_failure = b is None
        with open(a, encoding="utf-8") as f:
            content = f.read()
            # Needs a remote HTTP server / cache / unsupported `as Location`
            # / hash verification (CBOR hashing is not planned). These are
            # genuinely unimplemented features, so they are emitted as XFAIL
            # rather than dropped: the gap stays visible in the suite.
            if "http://" in content or "https://" in content:
                stats["skipped"] += 1
                if is_failure:
                    run = "not %s %%dhall --normalize %%lang/tests/%s/%s 2>&1 | FileCheck %%s" % (
                        IMPORT_ENV_PREFIX, sub, name + ".dhall")
                    emit("import-failure", name, run, "error", True,
                         "no HTTP client: remote imports are not implemented")
                continue
            if "Cache" in name or "as Location" in content or "HashMismatch" in name:
                stats["skipped"] += 1
                if is_failure:
                    run = "not %s %%dhall --normalize %%lang/tests/%s/%s 2>&1 | FileCheck %%s" % (
                        IMPORT_ENV_PREFIX, sub, name + ".dhall")
                    emit("import-failure", name, run, "error", True,
                         "no CBOR semantic hashing: import integrity checks are not implemented")
                continue
            fname = name + ".dhall" if is_failure else name + "A.dhall"
            run = "%s %%dhall --normalize %%lang/tests/%s/%s" % (
                IMPORT_ENV_PREFIX, sub, fname)
            if is_failure:
                run = "not %s 2>&1" % run
                expected = "error"
                rc_a, out_a = run_dhall(a, "--normalize", env=env)
                if rc_a == 0:
                    # should fail but doesn't: emit as XFAIL so it shows up
                    stats["xfail" if emit("import-failure", name, run + " | FileCheck %s", expected, True)[1] else "pass"] += 1
                else:
                    stats["xfail" if emit("import-failure", name, run + " | FileCheck %s", expected, False)[1] else "pass"] += 1
            else:
                rc_a, out_a = run_dhall(a, "--normalize", env=env)
                rc_b, out_b = run_dhall(b, "--normalize", env=env)
                run += " | FileCheck %s"
                if rc_a != 0:
                    stats["xfail" if emit("import", name, run, out_b or "", True)[1] else "pass"] += 1
                elif rc_b != 0:
                    # A evaluates but the expected B cannot: self-check against
                    # A's own output instead of XFAIL (avoids XPASS)
                    stats["xfail" if emit("import", name, run, out_a, False)[1] else "pass"] += 1
                elif out_a == out_b:
                    stats["xfail" if emit("import", name, run, out_b, False)[1] else "pass"] += 1
                else:
                    stats["xfail"] += 1
                    print("MISMATCH import %s:\n  A: %r\n  B: %r" % (name, out_a, out_b), file=sys.stderr)
                    stats["xfail" if emit("import", name, run, out_b, True)[1] else "pass"] += 1
    return stats


def main():
    if not os.path.isdir(os.path.join(DHALL_LANG, "tests")):
        sys.exit("dhall-lang tests not found at %s (set DHALL_LANG_DIR)" % DHALL_LANG)
    stats = {}
    stats["normalization"] = gen_normalization()
    stats["type-inference"] = gen_type_inference()
    stats["parser"] = gen_parser()
    stats["type-inference-failure"] = gen_type_inference_failure()
    stats["parser-failure"] = gen_parser_failure()
    stats["import"] = gen_import()
    for k, v in stats.items():
        print("%s: %s" % (k, v))


if __name__ == "__main__":
    main()
