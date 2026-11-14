# duild (dhall build) — consolidated design study + plan (2026-11-13, v2 after review)

> STATUS: implemented (phase 5 done). The build is duild's: `make build` is
> `duild build configs/variants/<id>.dhall` per variant and ninja executes.
> `configs/targets/*.dhall`, `configs/mk.dhall`, `kernel/Makefile`,
> `user/Makefile` and `lib/moosk/Makefile` are gone; the root Makefile is the
> bootstrap (dhallx + duild), the host CLI tools, the interactive QEMU targets
> and the test driver. This file stays as the design record — the decisions
> below are what got built.

Worktree: `scratch/duild` (branch `duild-plan`), main checkout untouched.
Inputs: `scratch/build-system-plan.md`, `~/dev/memories/*`, `~/dev/REVIEW.md`,
dhallx sources, current Makefiles + configs. Reviewed by a deepseek-model
subagent (report consolidated into decisions 18-21 + fixes below).

## 0. DECISIONS (user, via multiple choice — final)

1. Backend: duild RENDERS `build/<variant-id>/build.ninja` from dhall; **ninja
   executes** (depfile= + restat + command-hash rebuilds owned by ninja).
2. Runner: **own cargo crate at `utils/duild/`**, dhallx as path dependency.
3. Variants: **explicit list** of variant records (no implicit cartesian).
4. Schemas: **separate project-agnostic duild dhall library** (utils/duild/*.dhall).
5. Map extension: **generic `duild/Map : Type -> Type -> Type`** (Text/Natural
   keys only, others panic), persistent HAMT, Rc-shared, structural sharing,
   sorted iteration. Ops: Map/empty, insert, delete, merge (right-biased),
   lookup, toList, fromList, keys, size. Env = `Map Text Text`.
6. Target command: `cmd : List Step`, `Step = { exe : Text, args : List Text }`;
   `onError : < Stop | Continue >` default Stop. **Rendered shell-joined into
   one ninja command** (`&&`-chain for Stop, `;`-chain for Continue; quoting
   handled by duild).
7. Variants **replace** `configs/targets/*.dhall`: one dhall per variant carries
   config + build info. `utils/dhallconf.py`/`lit.cfg.py` must be updated to
   evaluate variant files (prerequisite for `make test` staying green).
8. Deps: ninja owns dep tracking (depfile=/-MMD/-MP). compile_commands.json:
   **both** — duild emits per-variant files at render time AND `ninja -t compdb`
   is available; root `compile_commands.json` = concatenation of variants.
9. Build layout: **`build/<variant-id>/`** contains build.ninja + all artifacts +
   compile_commands.json; nothing outside root `build/` EXCEPT the 9p test
   fixture share, which gets **hardlinked** from `build/<variant>/` into
   `tests/fixture/bin/` (QEMU 9p doesn't follow symlinks; hardlinks work).
10. Env: target env = inherited parent env merged with target's own (child
    wins); **full host process env passthrough** at execution.
11. Phony: `outputs = []` ⇒ phony/pseudo target. Names scoped per variant;
    default target = phony `all`.
12. duild CLI: `render`, `build`, `list`, `clean` subcommands; root Makefile
    shrinks to bootstrap + thin wrappers. **Interactive run targets
    (run/snake*/gdb/lldb) stay in the Makefile** — not duild targets.
13. The `duild/*` builtins are registered **only by the duild binary**; the
    plain `dhall` CLI stays pure standard dhall.
14. Toolchains: **record of Optionals** —
    `toolchains : { clang : Optional {...}, GCC : Optional {...}, Rust : Optional {...}, QEMU : Optional {...} }`
    (a variant uses several at once); the duplicated `config.toolchain` /
    `config.qemu` fields are removed so there's one source of truth.
    Interpretation via dhall-side converter functions (toolchains → Env/ninja
    vars), never pattern-matched by the Rust renderer. Generics ship in
    `utils/duild/toolchains.dhall`; moosk-specific ones (Homebrew LLVM,
    patched QEMU) in moosk's dhall files.
15. duild tests: `#[test]` unit tests in dhallx + utils/duild, PLUS lit/FileCheck
    under `tests/duild/` driven by one `#[test]` in utils/duild's cli.rs.
    XFAIL ok, XPASS not.
16. Naming: acronyms capitalized, BUT `clang` always lowercase, `GCC`/`QEMU`
    all-upper-case, `Rust` mixed case. dhallx accepts lowercase union labels
    (verified; upstream dhall wouldn't — pin with a lit test).
17. (superseded by 14) — toolchain union shape.
18. **Map implementation: dhallx core changes are allowed.** Implement the
    opaque map via a small core hook (`Context::set_custom_eval` called from
    `eval_builtin`'s catch-all, `try_eval_builtin` returning `Result<Option<_>>`
    so errors propagate) plus opaque-value support where needed; the duild
    builtins themselves live in `dhallx/extensions.rs`. Also fix the lexer
    module-prefix set to include every `/`-prefix so `duild/Map/insert`-style
    names lex (or use flat names if the fix is rejected).
19. Source enumeration: **hybrid** — explicit lists by default (hermetic),
    `duild/fsGlob` builtin available opt-in for big dirs (kernel/arch/*).
20. Variant identity: **new dims-based ids** (`build/rv64-release/` etc.);
    `make CONFIG=`, `dhallconf.py`, `lit.cfg.py` substitutions updated to the
    new names. Replace `dims` with explicit `id : Text` on the variant.
21. build.ninja is written only on content change (render to temp, compare,
    rename). Commands run with cwd = `build/<variant>/` (`ninja -C`); all
    paths in the ninja file relative to it; repo-root-relative `inputs` are
    rewritten. One documented path convention.

## 1. Goals / acceptance criteria (from build-system-plan.md)

1. Config (dhall) drives the build — single source of truth.
2. Really good dep tracking (depfiles, generated headers as real outputs).
3. Config/flag changes rebuild exactly affected rules (ninja command-hash +
   restat give this for free — the old flags.stamp hacks get deleted).
4. `make test` / run / tidy wrappers keep working from the user's POV.
5. Native compile_commands.json (decision 8).
6-9. Variants, everything under build/ (+hardlink exception), env inheritance,
   targets with deps + custom targets + phony.
10. No cmake/meson/bazel; Rust crates stay cargo; lit stays.

## 2. Architecture

```
configs/variants/<id>.dhall        (per-variant: config + toolchains + build, imports duild lib)
utils/duild/*.dhall                (project-agnostic library: types + toolchains.dhall + helpers)
utils/duild/ (cargo crate)         CLI: render/build/list/clean; renders build/<id>/build.ninja
dhallx/extensions.rs               duild/* builtins (Map HAMT, fs helpers, fsGlob) + core hook
build/<variant-id>/                build.ninja, artifacts, compile_commands.json (everything)
tests/duild/                       lit/FileCheck suite (+ %duild substitution in lit.cfg.py)
```

## 3. Core schemas (draft in duild.dhall)

- `Map k v` / `Env = Map Text Text` (opaque, extensions.rs).
- `Variant = { id : Text, config : <existing schema fields>, toolchains : Toolchains, build : Build }`
- `Toolchains = { clang : Optional {...}, GCC : Optional {...}, Rust : Optional {...}, QEMU : Optional {...} }`
- `Step = { exe : Text, args : List Text }`
- `Target = { name, deps : List Text, inputs, implicitInputs, outputs ([] => phony),
              cmd : List Step, onError, env : Env, depfile : Optional Text,
              restat : Bool, pool : Optional Text, description : Optional Text }`
  (defaults via a `mkTarget` helper record merged with `//`)
- `Build = { rootEnv : Env, targets : List Target, default : List Text }`

## 4. dhallx extensions (dhallx/extensions.rs + minimal core hook)

- Core: `Context::set_custom_eval` hook in eval_builtin catch-all;
  `try_eval_builtin -> Result<Option<_>>`; lexer prefix-set fix; opaque value
  support. Everything duild-specific in extensions.rs.
- `duild/Map` + ops (decision 5/18); `duild/fsGlob`, `duild/fsRead`,
  `duild/fsExists`. NO eval-time shell execution or fs writes (non-hermetic;
  cut per review M11). Shell invocation happens at ninja-execution time, not
  eval time.

## 5. Renderer rules (utils/duild crate)

- Evaluate variant dhall via dhallx (path dep), read `Build` record.
- Render build/<id>/build.ninja: one rule per unique cmd; edges per target;
  deps → ninja deps; outputs=[] → `build <name>: phony <deps>`; Step lists
  shell-joined per decision 6; depfile= + restat/pool/description mapped.
- Write only on content change (decision 21). Emit per-variant
  compile_commands.json (decision 8).
- Validation: unique ids/target names, no dangling deps, no cycles, no
  output collisions; object files under `build/<id>/obj/<full-relative-path>.o`
  (avoids earlycon.cc collision).
- CLI: `duild render <variant.dhall>`, `duild build <variant.dhall> [targets...]`
  (render + `ninja -C build/<id>`), `duild list <variant.dhall>`,
  `duild clean <variant.dhall|--all>` (semantics: per-variant dir; --all also
  cargo dirs; never deletes .ninja_deps of other variants).

## 6. Phases

1. dhallx core hook + extensions.rs (Map + fs), unit tests; lit pin for
   lowercase union labels.
2. utils/duild dhall library (duild.dhall, toolchains.dhall, map helpers),
   typechecks standalone (`duild check`-style gate via a lit test).
3. utils/duild crate: renderer + CLI + validation + tests/duild lit suite.
4. moosk configs/variants/*.dhall express current targets; dhallconf.py +
   lit.cfg.py + Makefile wrappers updated (hardlink fixture step included).
5. Byte-identical artifacts + `make test` green at every step; old Makefile
   path kept until the new one is proven, then deleted.

## 7. Non-goals

No cmake/meson/bazel; cargo stays cargo; lit/FileCheck stays; no remote
imports; no eval-time shell/fs-write builtins; interactive run targets stay
in make.

## 8. General preferences applied (~/dev/REVIEW.md + moos memories)

- Maintainability/simplicity first; no dup or dead code (import-resolution
  callback shared via dhallx, not copied into duild); compact comments; named
  constants; HACKs marked; TODO/FIXME for later perf only; root-cause fixes.
- Rust: idiomatic, enums+match, flat crate root, Error enum at root,
  nostd+alloc lib + std feature for CLIs, acronyms capitalized (but clang
  lowercase, GCC/QEMU upper, Rust mixed — decision 16).
- Hyphen-case filenames; no `// ====` banners; fewer bigger files.
- Process: incremental green commits, NEVER `git add -A`, trailer
  "Generated by Mistral Vibe. / Co-Authored-By: Mistral Vibe <vibe@mistral.ai>";
  this work lives in worktree `scratch/duild` (branch duild-plan).
- Dhall-first: whatever can be done in Dhall should be Dhall; no
  package.dhall Prelude — import concrete files only.
- Tests: lit/FileCheck under tests/ (tests/duild/), fewer bigger tests,
  XFAIL ok / XPASS not; flaky = bug.
