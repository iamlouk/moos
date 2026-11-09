#!/usr/bin/env python3
"""runwast.py — official-suite oracle driver for test-moosk-wasm.

Runs .wast files (wasm/wasmspec/test/core or hand-written) against the
runtime: wast2json (wabt) converts to JSON + .wasm fixtures in a temp
dir, this driver converts each JSON command into `serve` protocol
requests, keeps the instance/name registry, compares outcomes against
the expectations, and prints a summary line

    SUMMARY: pass P fail F skip S

that lit / FileCheck targets. The C tool holds only resident state;
ALL conversion, comparison and pass/fail judgement lives here.

Usage: runwast.py [--tool PATH] [--wast2json PATH] FILE.wast...
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile

WAST2JSON_FLAGS = ["--enable-function-references"]


class Tool:
    """One resident `serve` process per wast file."""

    def __init__(self, path, backend=None):
        self.path = path
        self.backend = backend
        self.proc = None

    def start(self):
        self.stop()
        cmd = [self.path, "serve"]
        if self.backend:
            cmd += ["--backend", self.backend]
        self.proc = subprocess.Popen(
            cmd, stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, text=True, bufsize=1)

    def stop(self):
        if self.proc:
            self.proc.stdin.close()
            self.proc.wait()
            self.proc = None

    def req(self, line):
        """One request line -> one response line (crash -> 'err EOF')."""
        if self.proc is None or self.proc.poll() is not None:
            return "err tool died"
        self.proc.stdin.write(line + "\n")
        self.proc.stdin.flush()
        resp = self.proc.stdout.readline()
        if not resp:
            return "err tool died"
        return resp.rstrip("\n")


def arg_str(vals):
    """JSON arg list -> protocol ARGS (or '-')."""
    if not vals:
        return "-"
    return ",".join(f"{v['type']}:{v['value']}" for v in vals)


def parse_got(words):
    """'ok' result words -> list of (type, payload) or None."""
    out = []
    for w in words:
        t, _, payload = w.partition(":")
        out.append((t, payload))
    return out


def match_one(exp, got):
    """Expected JSON value vs got (type, payload). True = ok."""
    et, ev = exp["type"], exp.get("value")
    gt, gp = got
    # wabt emits nan:canonical/arithmetic either as the type or as the
    # value of an f32/f64 expected entry
    nan = et if et.startswith("nan:") else (
        ev if isinstance(ev, str) and ev.startswith("nan:") else None)
    if nan is not None:
        if nan == "nan:canonical":
            if gt == "f32":
                return (int(gp) & 0x7FFFFFFF) == 0x7FC00000
            if gt == "f64":
                return (int(gp) & 0x7FFFFFFFFFFFFFFF) == 0x7FF8000000000000
        elif nan == "nan:arithmetic":
            if gt == "f32":
                return (int(gp) & 0x7FFFFFFF) >= 0x7FC00000
            if gt == "f64":
                return (int(gp) & 0x7FFFFFFFFFFFFFFF) >= 0x7FF8000000000000
        return False
    if et == "externref":
        # host extern identity: the tool echoes the integer (0 = null,
        # matching ref.null extern == host value 0 in our runtime)
        return gt == "extern" and gp == ("0" if ev == "null" else ev)
    if et not in ("i32", "i64", "f32", "f64"):
        # funcref: only null vs non-null is observable (the tool
        # reports both as "ref"); expected hostref numbers count
        # as nonnull
        if gt != "ref":
            return False
        if ev == "null":
            return gp == "null"
        return gp == "nonnull"
    if et != gt:
        return False
    if et == "i32":
        return (int(ev) & 0xFFFFFFFF) == (int(gp) & 0xFFFFFFFF)
    if et == "i64":
        return (int(ev) & 0xFFFFFFFFFFFFFFFF) == int(gp)
    if et in ("f32", "f64"):
        return int(ev) == int(gp)  # raw bit patterns, unsigned decimal
    # funcref/externref: only null vs non-null is observable (the tool
    # reports both as "ref"); expected hostref numbers count as nonnull
    if gt != "ref":
        return False
    if ev == "null":
        return gp == "null"
    return gp == "nonnull"


class Runner:
    def __init__(self, tool, out=sys.stdout):
        self.tool = tool
        self.out = out
        self.pass_n = self.fail_n = self.skip_n = 0
        self.ids = {}          # module name -> instance id
        self.last = None       # most recent instance id
        self.next_id = 0

    def note(self, msg):
        print(msg, file=self.out)

    def fail(self, line, kind, msg):
        self.fail_n += 1
        self.note(f"FAIL [{line}] {kind}: {msg}")

    def alloc_id(self):
        i = str(self.next_id)
        self.next_id += 1
        return i

    def run_file(self, wast, workdir):
        """One serve session per wast file. Returns True if all green."""
        jsonfile = os.path.join(workdir, "suite.json")
        r = subprocess.run(
            ["wast2json", *WAST2JSON_FLAGS, wast, "-o", jsonfile],
            capture_output=True, text=True)
        if r.returncode != 0:
            self.note(f"SKIP {os.path.basename(wast)} "
                      f"(wast2json: {r.stderr.strip().splitlines()[0]})")
            return None
        with open(jsonfile) as f:
            cmds = json.load(f).get("commands", [])

        self.ids = {}
        self.last = None
        self.next_id = 0
        self.tool.start()
        ok = True
        for c in cmds:
            if not self.command(c, workdir):
                ok = False
        self.tool.stop()
        return ok

    def resolve(self, modname):
        if modname in (None, "-"):
            return self.last
        return self.ids.get(modname)

    def command(self, c, dirpath):
        t = c["type"]
        line = c.get("line", 0)

        if t == "module":
            fn = c.get("file") or c.get("filename")
            if fn is None:
                self.skip_n += 1  # inline/text module: no binary to load
                return True
            iid = self.alloc_id()
            resp = self.tool.req(
                f"load {iid} {os.path.join(dirpath, fn)}")
            if resp == "ok":
                self.last = iid
                name = c.get("name")
                if name:
                    self.ids[name] = iid
                self.pass_n += 1
                return True
            self.last = None  # dead module: drop anonymous context
            self.fail(line, "module", f"load {fn}: {resp}")
            return False

        if t == "register":
            src = c.get("name")
            iid = self.resolve(src)
            as_name = c.get("as")
            if iid is not None and as_name:
                self.ids[as_name] = iid
                # tell the tool: func imports from modules named
                # `as_name` now resolve to this instance
                self.tool.req(
                    f"register {as_name.encode('utf-8').hex()} {iid}")
            self.skip_n += 1  # bookkeeping, no assertion
            return True

        if t in ("assert_invalid", "assert_malformed"):
            fn = c.get("filename")
            if fn is None:
                self.skip_n += 1  # text-module case (wabt's domain)
                return True
            resp = self.tool.req(
                f"validate {os.path.join(dirpath, fn)}")
            if resp == "ok":
                self.fail(line, t, f"accepted bad module {fn}")
                return False
            self.pass_n += 1
            return True

        if t == "assert_uninstantiable":
            fn = c.get("filename")
            if fn is None:
                self.skip_n += 1
                return True
            iid = self.alloc_id()
            resp = self.tool.req(
                f"load {iid} {os.path.join(dirpath, fn)}")
            if resp == "ok":
                self.fail(line, t, f"module {fn} instantiated fine")
                return False
            self.pass_n += 1
            return True

        if t == "assert_unlinkable":
            self.skip_n += 1  # linking/imports beyond func-only
            return True

        # get/set actions: exported-global reads/writes
        if t == "action" and c["action"].get("type") in ("get", "set"):
            a = c["action"]
            iid = self.resolve(a.get("module"))
            if iid is None:
                self.skip_n += 1
                return True
            fh = a["field"].encode("utf-8").hex() or "--"
            if a["type"] == "get":
                resp = self.tool.req(f"get {iid} {fh}")
                if resp == "ok" or resp.startswith("ok "):
                    self.pass_n += 1
                    return True
                self.fail(line, "get", f"{a['field']}: {resp}")
                return False
            v = arg_str(a.get("args", []))
            if v == "-":
                resp = self.tool.req(f"set {iid} {fh}")
            else:  # single value: type:value
                resp = self.tool.req(f"set {iid} {fh} {v}")
            if resp == "ok":
                self.pass_n += 1
                return True
            self.fail(line, "set", f"{a['field']} = {v}: {resp}")
            return False

        if t in ("assert_return", "assert_trap", "assert_exhaustion",
                 "action") and c["action"].get("type") in ("get", "set"):
            # assert_return of a get: compare the global's value; a set
            # returns no values
            a = c["action"]
            iid = self.resolve(a.get("module"))
            if iid is None:
                self.skip_n += 1
                return True
            fh = a["field"].encode("utf-8").hex() or "--"
            if a["type"] == "get":
                resp = self.tool.req(f"get {iid} {fh}")
                if not (resp == "ok" or resp.startswith("ok ")):
                    self.fail(line, t, f"get {a['field']}: {resp}")
                    return False
                got = parse_got(resp.split()[1:])
                exp = c.get("expected", [])
                if len(got) != len(exp):
                    self.fail(line, t, f"get {a['field']}: arity mismatch")
                    return False
                for e, g in zip(exp, got):
                    if not match_one(e, g):
                        self.fail(line, t, f"get {a['field']}: got "
                                  f"{g[0]}:{g[1]}, want {e}")
                        return False
                self.pass_n += 1
                return True
            # set
            v = arg_str(a.get("args", []))
            resp = (self.tool.req(f"set {iid} {fh}") if v == "-" else
                    self.tool.req(f"set {iid} {fh} {v}"))
            if resp == "ok" and not c.get("expected"):
                self.pass_n += 1
                return True
            self.fail(line, t, f"set {a['field']} = {v}: {resp}")
            return False

        if t in ("action", "assert_return", "assert_trap",
                 "assert_exhaustion"):
            a = c["action"] if t != "action" else c["action"]
            iid = self.resolve(a.get("module"))
            if iid is None:
                self.skip_n += 1
                return True
            # field names are hex-encoded on the wire (they may
            # contain spaces/control bytes/NUL)
            field = a["field"]
            fh = field.encode("utf-8").hex() or "--"
            args = arg_str(a.get("args", []))
            resp = self.tool.req(f"invoke {iid} {fh} {args}")

            if t == "action":
                if resp == "ok" or resp.startswith("ok") or \
                        resp.startswith("exit"):
                    self.pass_n += 1
                    return True
                self.fail(line, "invoke", f"{field}({args}): {resp}")
                return False

            if t == "assert_return":
                words = resp.split()
                if not (resp == "ok" or resp.startswith("ok ")):
                    self.fail(line, t, f"{field}: {resp}")
                    return False
                got = parse_got(words[1:])
                exp = c.get("expected", [])
                if len(got) != len(exp):
                    self.fail(line, t,
                              f"{field}: arity {len(got)} != {len(exp)}")
                    return False
                bad = None
                for e, g in zip(exp, got):
                    if not match_one(e, g):
                        bad = (e, g)
                        break
                if bad:
                    self.fail(line, t, f"{field}: got {bad[1][0]}:"
                              f"{bad[1][1]}, want {bad[0]}")
                    return False
                self.pass_n += 1
                return True

            # assert_trap / assert_exhaustion
            want = "call stack exhausted" if t == "assert_exhaustion" \
                else c.get("text", "")
            if resp == f"trap {want}":
                self.pass_n += 1
                return True
            self.fail(line, t, f"{field}: {resp}, want trap '{want}'")
            return False

        self.skip_n += 1  # unknown command (assert_unlinkable handled)
        return True


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("wast", nargs="+")
    ap.add_argument("--tool", default=os.path.join(
        os.path.dirname(__file__), "..", "..", "build",
        "test-moosk-wasm"))
    ap.add_argument("--backend", default=None,
                    help="interp (default) or jit")
    args = ap.parse_args()
    if not os.path.exists(args.tool):
        print(f"tool not found: {args.tool} (make wasm-tool)",
              file=sys.stderr)
        return 2

    tool = Tool(args.tool, args.backend)
    runner = Runner(tool)
    all_ok = True
    for wast in args.wast:
        workdir = tempfile.mkdtemp(prefix="runwast.")
        try:
            ok = runner.run_file(wast, workdir)
            if ok is None:
                all_ok = False  # generation failure counts as not-green
        finally:
            shutil.rmtree(workdir, ignore_errors=True)
    print(f"SUMMARY: pass {runner.pass_n}, fail {runner.fail_n}, "
          f"skip {runner.skip_n}")
    return 0 if all_ok and runner.fail_n == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
