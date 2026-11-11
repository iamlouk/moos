#!/usr/bin/env python3
"""List the files compile_commands.json covers (one per line, .S excluded).

Used by the root Makefile's `tidy` target: clang-tidy is invoked once per
file because batching mis-handles same-named headers across include roots.
"""
import json
import os
import sys

d = json.load(open(sys.argv[1] if len(sys.argv) > 1 else "compile_commands.json"))
files = {os.path.normpath(os.path.join(e["directory"], e["file"])) for e in d}
print("\n".join(sorted(f for f in files if not f.endswith(".S"))))
