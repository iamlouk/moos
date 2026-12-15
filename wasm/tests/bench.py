#!/usr/bin/env python3
"""bench.py — wall-time micro-benchmarks for the moos-wasm JIT vs interp.

Each bench is a .wat in wasm/tests/bench/ exporting `run(n) -> i32` with an
internal loop. For every backend (interp/jit) the driver starts one
resident `serve` process, loads the module once, and times `invoke run N`
(reps times, best-of), checking that all backends return the same value.

Usage: bench.py [--tool PATH] [--backends interp,jit] [--reps R] [BENCH...]
Prints one line per bench/backend: `BENCH BACKEND SECONDS RESULT`.
"""
import argparse
import os
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
BENCH_DIR = os.path.join(HERE, "bench")

# iterations per invoke, per bench (kept ~0.1-0.5 s under the JIT)
ITERS = {
    "constarith": 20_000_000,
    "constfold": 20_000_000,
    "cfonly": 20_000_000,
    "leftconst": 20_000_000,
    "sumloop": 20_000_000,
    "memloop": 20_000_000,
    "fib": 27,
    "popcnt": 10_000_000,
}


def run_bench(tool, backend, wat, iters, reps):
    with tempfile.TemporaryDirectory() as td:
        wasm = os.path.join(td, "b.wasm")
        subprocess.run(["wat2wasm", wat, "-o", wasm], check=True)
        proc = subprocess.Popen(
            [tool, "serve", "--backend", backend],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
        try:
            proc.stdin.write(f"load 0 {wasm}\n")
            proc.stdin.flush()
            assert proc.stdout.readline().strip() == "ok"
            name = "run".encode().hex()
            best = None
            result = None
            for _ in range(reps):
                t0 = time.perf_counter()
                proc.stdin.write(f"invoke 0 {name} i32:{iters}\n")
                proc.stdin.flush()
                resp = proc.stdout.readline().strip()
                dt = time.perf_counter() - t0
                assert resp.startswith("ok i32:"), resp
                result = resp
                best = dt if best is None else min(best, dt)
            return best, result
        finally:
            proc.stdin.close()
            proc.wait()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--tool", default=os.environ.get(
        "MOOS_WASM_BIN", "build/wasm/debug/moos-wasm"))
    ap.add_argument("--backends", default="interp,jit")
    ap.add_argument("--reps", type=int, default=5)
    ap.add_argument("benches", nargs="*")
    args = ap.parse_args()

    benches = args.benches or sorted(
        f[:-4] for f in os.listdir(BENCH_DIR) if f.endswith(".wat"))
    results = {}
    for b in benches:
        wat = os.path.join(BENCH_DIR, b + ".wat")
        for backend in args.backends.split(","):
            sec, resp = run_bench(args.tool, backend, wat, ITERS[b], args.reps)
            results[(b, backend)] = (sec, resp)
            print(f"{b} {backend} {sec:.4f} {resp}", flush=True)
    # cross-backend result equality (interp/jit parity on the benches)
    for b in benches:
        vals = {results[(b, be)][1] for be in args.backends.split(",")
                if (b, be) in results}
        if len(vals) > 1:
            print(f"MISMATCH {b}: {vals}", file=sys.stderr)
            sys.exit(1)


if __name__ == "__main__":
    main()
