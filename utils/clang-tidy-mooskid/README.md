# clang-tidy-mooskid — moos(k) custom clang-tidy plugin

`mooskid` is a clang-tidy plugin module built from `mooskid-tidy.cc` against
the host LLVM (`make tidy-plugin`, artifacts in `build/tidy-plugin/`).
`make tidy` `--load`s it and `.clang-tidy` enables its check by default.

## Check: mooskid-mouk-no-block-context

Flags calls to functions annotated `MOOSK_MAY_BLOCK`
(`annotate("moosk_may_block")`, see `lib/moosk/moosk/attrs.hh`) when the
lexically enclosing function must never block:

- the enclosing function is annotated `MOOSK_NO_BLOCK`, or
- the enclosing function is annotated `MOOSK_REQUIRES(sched_lock)`, or
- the enclosing function is a known no-block root (irq handlers, timer
  tick, resched IPI, per-cpu idle task) listed in `no-block-lists.txt`.

The check is a `WarningsAsErrors` entry in `.clang-tidy`, so `make tidy`
fails on any new violation (ratchet). Design: `scratch/r2-g-sched.md` §3.

First cut, known limits: only direct calls are matched (no indirect calls
through function pointers/ops tables), and only the lexically enclosing
function is inspected — no transitive caller analysis across functions yet.

## no-block-lists.txt format

One entry per line, `#` starts a comment, paths relative to the repo root:

- `[roots]` — qualified function names that are no-block roots. A single
  `*` is a wildcard (`*_isr` matches every `*_isr` function).
- `[allow]` — known-clean call sites to suppress while ratcheting down:
  either `<file>:<line>` for one call site, or a qualified function name to
  suppress every flagged call inside that function. Remove entries as the
  underlying call sites get fixed; the goal is an empty `[allow]`.

The file path is passed via the `mooskid-mouk-no-block-context.ListFile`
check option in `.clang-tidy` (resolved relative to the directory clang-tidy
runs in, i.e. the repo root under `make tidy`).

## Building

```
make tidy-plugin          # from the repo root; uses LLVM_PREFIX
```

The plugin links only `libclang-cpp`/`libLLVM` and leaves clang-tidy's own
symbols undefined (`-undefined dynamic_lookup`): they resolve from the
clang-tidy process at `dlopen` time. Linking `libclangTidy.a` into the
plugin would give it a second `ClangTidyModuleRegistry` instance and the
module would never register.
