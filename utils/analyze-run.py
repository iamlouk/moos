#!/usr/bin/env python3
"""Run clang --analyze once per compile_commands.json entry (root Makefile
`analyze`). See compdb.py for why each file is run with its own entry's flags.

The malloc checker picks up the ownership_* attrs in moosk/attrs.h. Must be
run from the repo root (CWD of the analyzer).

Usage: analyze-run.py <compile_commands.json> <clang> [jobs]
"""
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

from compdb import clean_args, entries_by_file

# flags that only make sense for a real compile/link, not for --analyze
DROP = ("-flto", "-Werror", "-MMD", "-MP")


def main():
    db_path, clang = sys.argv[1], sys.argv[2]
    jobs = int(sys.argv[3]) if len(sys.argv) > 3 else 8
    by_file = entries_by_file(db_path)

    def run(item):
        abs_file, e = item
        args = [a for a in clean_args(e, abs_file) if not a.startswith(DROP)]
        cmd = [clang, "--analyze", "-Xanalyzer", "-analyzer-output=text"]
        p = subprocess.run(cmd + args + [abs_file], capture_output=True, text=True)
        return "\n".join(
            line
            for line in (p.stdout + p.stderr).splitlines()
            if "warning" in line or "error" in line
        )

    with ThreadPoolExecutor(max_workers=jobs) as ex:
        for out in ex.map(run, sorted(by_file.items())):
            if out:
                sys.stdout.write(out + "\n")
    print("analyze: done (no output above = clean)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
