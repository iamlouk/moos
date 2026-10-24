#!/usr/bin/env python3
"""Convert wast2json output into the simple line format consumed by
`test-moosk-wasm script` (the C tool never sees JSON).

Usage: wast2script.py FILE.json [OUTFILE]   (default: FILE with .script)

Line format (one command per line, first token = wast line no):
  N module FILE NAME
  N register NAME
  N invoke MOD FIELD ARGS
  N assert_return MOD FIELD ARGS EXPECTED
  N assert_trap MOD FIELD ARGS TEXT
  N assert_exhaustion MOD FIELD ARGS TEXT
  N assert_invalid FILE
  N assert_malformed FILE
  N assert_uninstantiable FILE
  N assert_unlinkable FILE        (runner skips these)
MOD is "-" for the most recent instance; ARGS/EXPECTED are
comma-separated type:value lists or "-" for none. TEXT (trap reason)
may contain spaces and runs to end of line.
"""
import json
import os
import sys


def vals(arr):
    if not arr:
        return "-"
    out = []
    for v in arr:
        if v["type"].startswith("nan:"):
            out.append(v["type"])  # nan:canonical / nan:arithmetic
        else:
            out.append(v["type"] + ":" + str(v["value"]))
    return ",".join(out)


def main():
    if len(sys.argv) < 2:
        print(__doc__)
        return 2
    src = sys.argv[1]
    dst = sys.argv[2] if len(sys.argv) > 2 else src[: -len(".json")] + ".script"
    with open(src) as f:
        data = json.load(f)
    lines = []
    for c in data.get("commands", []):
        t = c["type"]
        ln = c.get("line", 0)
        if t == "module":
            name = c.get("name", "-")
            if name is None:
                name = "-"
            mf = c.get("file") or c.get("filename")
            if not mf:
                # inline (module binary ...) — nothing to load
                lines.append(f"{ln} skip")
                continue
            lines.append(f"{ln} module {mf} {name}")
        elif t == "register":
            lines.append(f"{ln} register {c.get('as', '-')}")
        elif t in ("assert_malformed", "assert_invalid", "assert_unlinkable",
                   "assert_uninstantiable"):
            fn = c.get("filename")
            if fn is None:
                continue  # text-module case: nothing binary to check
            lines.append(f"{ln} {t} {fn}")
        elif t in ("action", "assert_return", "assert_trap",
                   "assert_exhaustion"):
            a = c["action"]
            at = a.get("type")
            if at != "invoke":
                continue  # get/set: unsupported, skipped upstream
            mod = a.get("module", "-")
            if mod is None:
                mod = "-"
            field = a["field"]
            args = vals(a.get("args", []))
            if t == "action":
                cmd = "invoke"
            else:
                cmd = t
            if t == "assert_return":
                exp = vals(c.get("expected", []))
                lines.append(f"{ln} {cmd} {mod} {field} {args} {exp}")
            elif t in ("assert_trap", "assert_exhaustion"):
                text = c.get("text", "").replace(" ", "_")
                lines.append(f"{ln} {cmd} {mod} {field} {args} {text}")
            else:
                lines.append(f"{ln} {cmd} {mod} {field} {args}")
        else:
            # unknown command: ignore (counts as nothing; the runner
            # reports skips for lines it does not recognize anyway)
            pass
    with open(dst, "w") as f:
        f.write("\n".join(lines) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
