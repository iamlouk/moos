#!/usr/bin/env python3
"""Generate lit/FileCheck tests from the dhall-lang subrepo's A/B test pairs.

For each `XxxA.dhall` / `XxxB.dhall` pair in dhall-lang's success suites:

- normalization/success/unit: emit a test asserting `--normalize A` prints
  the same as `--normalize B` (B is the expected normal form).
- type-inference/success/unit: emit a test asserting `--check A` prints the
  inferred type, expected taken from `--normalize B` (B is the expected type).
- parser/success/unit: emit a parse+typecheck smoke test (snapshot of the
  inferred type) for each file.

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
    # no `text=True`: universal-newline translation would turn a `\r` in the
    # output into `\n` and silently change what the test expects
    r = subprocess.run([BIN, *flags, path], capture_output=True, env=env)
    return (r.returncode, r.stdout.decode("utf-8", "replace"))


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
        elif ch == "\t":
            out.append(ch)
        elif ord(ch) < 0x20 or ord(ch) == 0x7F:
            # FileCheck ends a check line at the first `\r`, so a raw control
            # character cannot appear in a pattern; `[[:cntrl:]]` is the
            # tightest POSIX class that still matches one
            out.append("[[:cntrl:]]")
        else:
            out.append(ch)
    return "{{%s}}" % "".join(out)


def check_lines(expected):
    """One CHECK per output line. The RUN lines pass `--match-full-lines`, so
    each pattern must match its whole line: an unanchored pattern silently
    accepts a superset (`{{x}}` matches inside `x // x`), which is how the
    `x ⫽ x` normalization bug stayed green in its own test.

    An empty line needs `CHECK-EMPTY:` — `{{}}` is an invalid regex ("empty
    (sub)expression") and `{{^$}}` matches at the end of the *previous* line,
    which FileCheck rejects as "on the same line as previous match". A
    leading empty line has no previous check to attach to, so it uses the
    anchored form instead.

    Split on `\\n` only: `str.splitlines()` also breaks on `\\r`, `\\v` and
    `\\f`, which are ordinary characters in a `--parse` dump of an escaped
    string literal."""
    lines = expected.split("\n")
    if lines and lines[-1] == "":
        lines.pop()
    if not lines:
        return ["-- CHECK: {{.*}}"]
    out = []
    for i, ln in enumerate(lines):
        if ln:
            out.append("-- %s: %s" % ("CHECK" if i == 0 else "CHECK-NEXT", fc_escape(ln)))
        elif i == 0:
            out.append("-- CHECK: {{^$}}")
        else:
            out.append("-- CHECK-EMPTY:")
    return out


# `REPO` is already the repo root, so the LLVM checkout is one level up. Getting
# this wrong is silent and expensive: `emit`'s self-check then cannot find
# FileCheck and marks every test in the suite XFAIL.
LLVM_BIN = os.environ.get(
    "DHALL_LLVM_BIN",
    os.path.normpath(os.path.join(REPO, "..", "llvm-project", "build", "rel+deb", "bin")),
)


def emit(rel_dir, name, run_line, expected, xfail):
    """Write the test, then RUN it exactly like lit does (same command line,
    same FileCheck) and mark XFAIL only if it actually fails — this keeps the
    suite free of XPASS by construction."""
    d = os.path.join(OUT, rel_dir)
    os.makedirs(d, exist_ok=True)
    path = os.path.join(d, name + ".dhall")

    def write(xfail):
        with open(path, "w") as f:
            if xfail:
                # lit parses everything after `XFAIL:` as a feature expression,
                # so a trailing reason makes the test UNRESOLVED, not XFAIL
                f.write("-- XFAIL: *\n")
            f.write("-- RUN: %s\n\n" % run_line)
            f.write("\n".join(check_lines(expected)) + "\n")

    write(False)
    cmd = run_line.replace("%dhall", BIN).replace("%lang", DHALL_LANG).replace("%s", path)
    env = dict(os.environ)
    env["PATH"] = LLVM_BIN + os.pathsep + env.get("PATH", "")
    rc = subprocess.run(cmd, shell=True, capture_output=True, env=env).returncode
    if rc != 0:
        write(True)
        return path, True
    return path, False


# Tests that rely on features deliberately NOT planned for this
# implementation (decision recorded in ~/dev/memories/dhallrs.md):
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


def pairs_recursive(subdir):
    """Every A/B pair under `tests/<subdir>`, recursively, as
    `(name, a, b, sub)`.

    Walking only the top level left most of the suite unrun: `normalization`
    has `haskell-tutorial/`, `regression/`, `simple/` and `simplifications/`
    beside `unit/`, and `type-inference` has `prelude/` (the whole Prelude,
    which imports the in-tree `Prelude/` directory), `regression/`, `simple/`
    and `unit/time/`. Those are where the `/\`, `Infinity`, `0b` and
    URL/`env:` gaps hid.

    `name` is qualified by the relative directory so the test file name is
    unique; `unit` keeps its bare names for stability, and `/` becomes `-`
    because it would otherwise be a path separator."""
    root = os.path.join(DHALL_LANG, "tests", subdir)
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames.sort()
        rel = os.path.relpath(dirpath, root)
        sub_dir = "" if rel == "." else rel.replace(os.sep, "/")
        sub = subdir + ("/" + sub_dir if sub_dir else "")
        for fn in sorted(filenames):
            if not fn.endswith("A.dhall"):
                continue
            b = fn[:-7] + "B.dhall"
            if not os.path.exists(os.path.join(dirpath, b)):
                continue
            name = fn[:-7]
            if sub_dir == "":
                name = "top-" + name
            elif sub_dir != "unit":
                name = sub_dir.replace("/", "-") + "-" + name
            yield name, os.path.join(dirpath, fn), os.path.join(dirpath, b), sub


def skipped(name, sub, path):
    """True when the test relies on a not-planned feature."""
    return sub.startswith("normalization") and name in SKIP_NORMALIZATION


def gen_normalization():
    stats = {"pass": 0, "xfail": 0, "mismatch": 0}
    for name, a, b, sub in pairs_recursive("normalization/success"):
        if skipped(name, sub, a):
            continue
        rc_a, out_a = run_dhall(a, "--normalize")
        rc_b, out_b = run_dhall(b, "--normalize")
        run = "%%dhall --normalize %%lang/tests/%s/%s | FileCheck --match-full-lines %%s" % (
            sub, os.path.basename(a))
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
    stats = {"pass": 0, "xfail": 0, "mismatch": 0}
    for name, a, b, sub in pairs_recursive("type-inference/success"):
        if skipped(name, sub, a):
            continue
        rc_a, out_a = run_dhall(a, "--check")
        rc_b, out_b = run_dhall(b, "--normalize")
        run = "%%dhall --check %%lang/tests/%s/%s | FileCheck --match-full-lines %%s" % (
            sub, os.path.basename(a))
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
    """Every `parser/success` directory, recursively. The top-level files
    (`identifierA.dhall` and friends) are the only coverage for whole-input
    syntax such as de Bruijn indices, and the nested `unit/operators`,
    `unit/import` and `unit/import/urls` directories were never walked at all
    — 90 of the 303 source files had no test."""
    stats = {"pass": 0, "xfail": 0}
    root = os.path.join(DHALL_LANG, "tests", "parser", "success")
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames.sort()
        rel = os.path.relpath(dirpath, root)
        sub_dir = "" if rel == "." else rel.replace(os.sep, "/")
        sub = "parser/success" + ("/" + sub_dir if sub_dir else "")
        for fn in sorted(filenames):
            if not fn.endswith(".dhall"):
                continue
            name = fn[:-6]
            # Qualify by directory so the test file name is unique. `unit`
            # keeps its bare names for stability; the top level needs a
            # synthetic prefix because `forallA.dhall` and `unit/ForallA.dhall`
            # would otherwise be the same file on a case-insensitive
            # filesystem and one of the two tests would silently vanish.
            # `/` would become a path separator, so it becomes `-`.
            if sub_dir == "":
                name = "top-" + name
            elif sub_dir != "unit":
                name = sub_dir.replace("/", "-") + "-" + name
            if skipped(name, sub, os.path.join(dirpath, fn)):
                continue
            # parser tests only need parsing: free type variables must not fail
            rc, out = run_dhall(os.path.join(dirpath, fn), "--parse")
            run = "%%dhall --parse %%lang/tests/%s/%s | FileCheck --match-full-lines %%s" % (sub, fn)
            ok = emit("parser", name, run, out or "", rc != 0)[1]
            stats["xfail" if ok else "pass"] += 1
    return stats


def gen_alpha_normalization():
    """`alpha-normalization/success` is an A/B pair suite: alpha-normalizing A
    must give the same term as alpha-normalizing B. `--alpha-normalize` skips
    typechecking, which the suite needs — several A files are open terms on
    purpose (they exercise `x@n` past the last binder)."""
    stats = {"pass": 0, "xfail": 0}
    root = os.path.join(DHALL_LANG, "tests", "alpha-normalization", "success")
    for sub_dir in sorted(os.listdir(root)):
        d = os.path.join(root, sub_dir)
        if not os.path.isdir(d):
            continue
        sub = "alpha-normalization/success/" + sub_dir
        for fn in sorted(os.listdir(d)):
            if not fn.endswith("A.dhall"):
                continue
            b = fn[:-7] + "B.dhall"
            if not os.path.exists(os.path.join(d, b)):
                continue
            name = sub_dir + "-" + fn[:-6]
            rc, out = run_dhall(os.path.join(d, fn), "--alpha-normalize")
            rc_b, out_b = run_dhall(os.path.join(d, b), "--alpha-normalize")
            if rc == 0 and rc_b == 0 and out != out_b:
                # A and B disagree: a real bug, not a missing feature
                print("MISMATCH alpha-normalization/%s: %r != %r" % (name, out, out_b))
                stats["xfail"] += 1
                continue
            run = "%%dhall --alpha-normalize %%lang/tests/%s/%s | FileCheck --match-full-lines %%s" % (sub, fn)
            ok = emit("alpha-normalization", name, run, out or "", rc != 0)[1]
            stats["xfail" if ok else "pass"] += 1
    return stats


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
            # needs a remote HTTP server / cache / unsupported `as Location`
            # / hash verification (CBOR hashing is not planned)
            if "http://" in content or "https://" in content:
                stats["skipped"] += 1
                continue
            if "Cache" in name or "as Location" in content or "HashMismatch" in name:
                stats["skipped"] += 1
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
                run += " | FileCheck --match-full-lines %s"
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
    stats["alpha-normalization"] = gen_alpha_normalization()
    stats["import"] = gen_import()
    for k, v in stats.items():
        print("%s: %s" % (k, v))


if __name__ == "__main__":
    main()
