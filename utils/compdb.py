#!/usr/bin/env python3
"""compile_commands.json helpers shared by the tidy/analyze runners.

Why the runners work per entry instead of `clang-tidy -p . <files>` from the
repo root: shared sources (e.g. lib/moosk/*.cc) have several entries with
different directories, and a tool resolves an entry's relative -I flags
against the entry directory while the process CWD is the repo root — for the
lib/moosk entries (`-I.` with directory lib/moosk) that resolves to the wrong
directory and the file fails to compile. So each file is run with its own
entry's flags, with relative -I paths rewritten to absolute against the entry
directory. CWD stays the repo root, so .clang-tidy and the mooskid ListFile
(relative paths) resolve as before.
"""
import json
import os


def entries_by_file(db_path):
    """One entry per source file, LAST wins (matches compiledb's own
    last-wins, so the rv64 flags win for shared sources). .S entries are
    skipped."""
    by_file = {}
    for e in json.load(open(db_path)):
        f = os.path.normpath(os.path.join(e["directory"], e["file"]))
        if f.endswith(".S"):
            continue
        by_file[f] = e
    return by_file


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
