#!/usr/bin/env python3
"""Run clang-tidy once per compile_commands.json entry (root Makefile `tidy`).

See compdb.py for why each file is run with its own entry's flags instead of
one `clang-tidy -p .` invocation. Must be run from the repo root: that is the
CWD clang-tidy gets, so .clang-tidy and the mooskid ListFile resolve.

Usage: tidy-run.py <compile_commands.json> <clang-tidy> <plugin.so> [jobs]
"""
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

from compdb import clean_args, entries_by_file


def main():
    db_path, tidy, plugin = sys.argv[1], sys.argv[2], sys.argv[3]
    jobs = int(sys.argv[4]) if len(sys.argv) > 4 else 8
    by_file = entries_by_file(db_path)

    def run(item):
        abs_file, e = item
        cmd = [tidy, abs_file, "--quiet", "--load", plugin, "--"] + clean_args(
            e, abs_file
        )
        p = subprocess.run(cmd, capture_output=True, text=True)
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
