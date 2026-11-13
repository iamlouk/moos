#!/usr/bin/env python3
"""Run clang-tidy once per compile_commands.json entry (root Makefile `tidy`).

Why not just `clang-tidy -p . <files>` from the repo root: shared sources
(e.g. lib/moosk/*.cc) have several entries with different directories, and
clang-tidy resolves an entry's relative -I flags against the entry
directory while the process CWD is the repo root — for the lib/moosk entries
(`-I.` with directory lib/moosk) that resolves to the wrong directory and
the file fails to compile under clang-tidy. So instead each file is run
with its own entry's flags, with relative -I paths rewritten to absolute
against the entry directory. CWD stays the repo root, so .clang-tidy and
the mooskid ListFile (relative paths) resolve as before.

Dedup: one entry per file, LAST wins (matches compiledb's own last-wins, so
the rv64 flags win for shared sources). .S entries are skipped.

Usage: tidy-run.py <compile_commands.json> <clang-tidy> <plugin.so> [jobs]
"""
import json
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor


def clean_args(entry, abs_file):
    """Entry arguments minus compiler argv0, -c/-o, the source token; with
    relative -I paths made absolute against the entry directory."""
    out = []
    args = entry.get("arguments") or entry["command"].split()
    i = 1  # skip argv0
    while i < len(args):
        a = args[i]
        if a == "-c":
            i += 1
            continue
        if a == "-o":
            i += 2
            continue
        if a == "-I" and i + 1 < len(args):  # separate-token form
            p = args[i + 1]
            if not os.path.isabs(p):
                p = os.path.abspath(os.path.join(entry["directory"], p))
            out += ["-I", p]
            i += 2
            continue
        if a.startswith("-I") and not os.path.isabs(a[2:]):
            out.append("-I" + os.path.abspath(os.path.join(entry["directory"], a[2:])))
            i += 1
            continue
        if not a.startswith("-") and os.path.normpath(
            os.path.join(entry["directory"], a)
        ) == abs_file:
            i += 1  # the source file token
            continue
        out.append(a)
        i += 1
    return out


def main():
    db_path, tidy, plugin = sys.argv[1], sys.argv[2], sys.argv[3]
    jobs = int(sys.argv[4]) if len(sys.argv) > 4 else 8
    root = os.path.dirname(os.path.abspath(db_path))
    entries = json.load(open(db_path))
    by_file = {}
    for e in entries:  # later entries win (compiledb last-wins semantics)
        f = os.path.normpath(os.path.join(e["directory"], e["file"]))
        if f.endswith(".S"):
            continue
        by_file[f] = e

    def run(item):
        abs_file, e = item
        cmd = [tidy, abs_file, "--quiet", "--load", plugin, "--"] + clean_args(
            e, abs_file
        )
        p = subprocess.run(cmd, cwd=root, capture_output=True, text=True)
        return p.returncode, p.stdout + p.stderr

    failed = 0
    with ThreadPoolExecutor(max_workers=jobs) as ex:
        for rc, out in ex.map(run, sorted(by_file.items())):
            if out:
                sys.stdout.write(out)
            if rc != 0:
                failed += 1
    if failed:
        print(f"tidy-run: {failed} file(s) failed", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
