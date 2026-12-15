# MOOS(K)

A semi-heavily guided mostly LLM (Mistral Devstral Medium Latest (Oct. 2026) and GLM-5.3) generated impl. of a super simple minimalistic shitty thing
(calling it an OS would be too much) that can boot under QEMU on AArch64 (incl. under HVF virt. on Apple Silicon), RV64 and x86\_64.
Relies a lot on VirtIO (the only drivers not VirtIO based are UARTs).

The goal is to have something simple that I can play with that, even though a lot of code is from an LLM, is structured how I would have done
it and where I can jump in and impl. features I like myself should I want to.
I once started a from-scratch C compiler targeting RISC-V. That compiler is very very far away from being feature complete
and was written without LLMs in Rust. Self-hosting is not really a goal but it would be cool.
One big goal is having the code structured in a way that components can be written in different languages (Rust, C++, JS via QuickJS),
and be tested and used from user-space and kernel space (e.g. file systems via FUSE, WASM JITs via a CLI user-space test helper, ...).

Currently my end goal is to impl. the interesting/relevant parts of [_WebAssembly System Interface_](https://wasi.dev/), and being able to
run WASM binaries (JITed) in the kernel, and simple ELF binaries against a custom syscall interface in user-space.
In other aspects it shall be fairly Unix-like.

## Quick Start

```sh
# A variant is one dhall file: arch, archflags, drivers, device tree, the QEMU
# invocation and the toolchains. Add your own next to the existing ones.
ls configs/variants/

# Builds every variant into build/<id>/ (dhall -> build/<id>/build.ninja,
# ninja executes; kernel, device tree and user binaries in one go).
# `make CONFIG=rv64-qemu build` narrows it to a single variant.
make

# Boots the thing in QEMU (builds first).
make run-interactive-rv64

# Play snake inside moosk (via 9p, the host directory in `tests/fixture` will be mounted):
run /bin/rv64/snake

# Play the WASM snake in a QEMU GUI window on aarch64 virt (virtio-gpu framebuffer,
# steer with the arrow keys in the QEMU window via virtio-keyboard; the wasm binary
# is auto-run through dtb /chosen/bootargs via qemu -append):
make snake
# The WASM Game of Life (q quits, space pauses, r resets) the same way:
make gol
# Alternatives if the cocoa window stays black on macOS 26+:
make snake-vnc     # then connect a VNC client to 127.0.0.1:5900
make snake-curses  # renders in this terminal (ANSI), arrow keys from here
make gol-vnc gol-curses  # same for gol
```

## TODOs

Agents may tick off TODO items in this file. Keep this list SHORT — completed
work and its details live in the git history (round merges), not here.

- [ ] Build/test infra cleanups: move inline python invocations into `utils/`
      helper scripts (dhall/json driven; no custom `build/testenv` format).
- [ ] Address `FIXME`/`TODO` comments left in the sources.
- [ ] Shell improvements (drive-by cleanups only).
- [ ] User-space WASM apps (WASI) run as plain user tasks.
- [ ] Testsuite: `utils/` shared helper dir, drop `wasm-suite-jit`; keep
      coverage high with fewer, bigger tests.
- [ ] Config: adopt the `cfg::` knobs in all subsystems ("everything
      configurable" via the dhall config system).
- [ ] WASI/WASM: remaining p2 surface (poll_oneoff, sockets), wasm spec gaps
      (table imports etc.).
- [ ] FS: ISO9660 read-only in moos-fs; finish VFS nodes (mount points/cwd as
      nodes, lib/fs handle API); `rename` root fix.
- [ ] poll/ppoll syscalls for async I/O, kernel-wide.
- [ ] Host runner (`host/`, `moos-host`) rework: boot-load the arm64 moosk
      kernel in-process on an arm64 host (pthread per hart + timer signals,
      generic host trapframe in `kernel/arch/host/`, CLI sets up DTB + 9p +
      stdin/stdout console, Rust first-class in duild). Runs moosk ELF + WASM
      guests today.
- [ ] Resource-light pass: no busy-wait/spinning where avoidable, asserts
      always on (fail loudly on illegal state), min -O1 -g on all targets.
- [ ] Formatting/warnings: whole tree formatted with the pinned toolchain
      (clang-format 21.1.0 / rustfmt 1.8.0), zero clang/clippy warnings.

## Coding Style / Conventions

- Fewer, bigger files.
  As little code duplication as possible!
  Even between kernel and user-space impls. shall be shared where possible (see e.g. allocator and string formatting).
  Simplicity and readability is a priority.
  Named constants, no magic numbers.
  File names should be `hyphen-case` (no underscores; vendored trees exempt).
- No overly long comments, no comments at all on obvious things.
- Formatting/Style wise: LLVM style C/C++, see `.clang-format`.
  Use `const`, clang bounds safety annotations, guarded-by annotations, etc.
  At some point some parts may be implemented in Rust, but a JIT or OS would need so much unsafe anyways,
  that I prefer (annotated and statically analyzed) C/C++.
  Always explicitly (zero) initialize, use calloc instead of malloc, use designated initializers for structs where possible.
  As little void pointers as possible, forward-declarations are fine.
  - File suffixes `.cc` and `.hh` (use C++ everywhere, only exception: syscall interface related definitions).
  - NO RTTI, NO EXCEPTIONS, NO C++ STDLIB, NO VIRTUAL FUNCTIONS, NO INHERITANCE, NO `class`/`private`/`public`, NO TEMPLATES (outside the moosk stdlib)!
    C++ is used for exactly these features:
    - namespaces: Everything is below `moos`, below that: `wasm` (for everything WASM related),
      `hal` (for everything hardware specific, including the stuff currently starting with `mach_`).
      No namespaces deeper than that. Core functionality like task management etc. can just
      be in the `moos` namespace.
    - Constructors (or = 0 in struct definitions) and destructors: The main reason I even want C++. Lower risk of memory leaks etc.
      RAII IS ENCOURAGED: use destructors/RAII and scoped lock guards (guard<L>, see sched.hh) instead of manual lock/unlock or free pairs,
      and prefer the moosk.hh types (string/strref/buf/slice/refcnt) over raw char*/pointer+length pairs where appropriate (user, 2026-11-12).
      Other than using destructors in general, also use the (partly to be created) `lib/moosk`
      types for strings (simple non-null terminated owning string type, with short string optimization),
      string refs (akin to `string_view`), and reference counting (akin to `shared_ptr`),
      a `slice` type (generic templated view, just a base addr. and a length), and `buf` (generic templated owning, like C++ std::vector).
    - References and `auto` (use `auto` only for the base type: const, the reference ampersand, and the pointer star should always be used).
    - Lambdas: To be used instead of static functions only for use in ops. tables.
    - Non-virtual member (possibly static) functions of structs.
- NO NUL-TERMINATED STRINGS. Every string that crosses an API boundary is a `moosk::strref`
  (ptr + len) or a `moosk::string` — not even paths, dtb names, `puts()`-style output functions,
  or the Rust FFI use `char *` plus a terminator. The only places a NUL is scanned for are the
  `strref`/`string` constructors that build from a string literal or from a foreign
  NUL-terminated buffer (the dtb blob, the boot argv). Everything else passes a length.
- Testing via LLVM's `lit` and `FileCheck`, with test specific user-space binaries etc.
  Most tests should always run on every target architecture.
  For something like the WASM interpreter or JIT, linking the same code into a user-space test binary is the recommended approach.
- Every major kernel functionality shall be introspectable via the kernel-space built-in shell,
  with drivers etc. registering shell commands. Those can then also be used for test sequences.
- Simple `Makefile`s that follow the existing style: By default, everything is compiled and tested for every architecture.
  All build artifacts land in (subdirectories of) the root `build/...`.
  Utility targets (like running the test suite, static analysis via clang-tidy etc) in the root Makefile. 
- Simple, no overcomplication, no unnecessary complexity where not justified.
  Fucked-up stuff like x86 boot/startup oddities should be isolated in the `arch/` subdirs instead of needlessly complicating the main function.
- No mixing of architecture specific and common/shared code.
- No busy waiting or polling.
- Flaky tests or sudden performance drops are to be treated as bugs.
- Use vtables / ops structs to abstract away drivers/functionality.
  In general (especially e.g. in the WASM runtime/jit) prefer tables, named constants, extensibility, swappable impl. files or vtable impls., instead of lots of `if/else`.
- Stuff in LLM memories I yelled at about before...
