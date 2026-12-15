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

Agents may tick off TODO items in this file.

- [x] Migration to C++ (See coding style), I started `moosk.hh` as a initial stdlib, may need to extended and also add e.g. new/delete based on the allocator.
  - [x] Add a semi-generic moosk specific dense hashmap impl. with closed addressing.
        (`moosk::hmap` — DenseMap-style: linear probing, 1-bit-per-slot
        occupancy bitset, power-of-two capacity, Algorithm R deletion.
        Host-compiled header test in tests/moosk/hmap.cc.)
  - [x] Use C++ and `moosk.hh` types e.g. in elf.cc and sched.cc (e.g.: task name, env vars, paths like the cwd, etc should all be strref or string)...
        Done: task names, env keys/values, cwd and every path are `moosk::string`/`strref`,
        and no `const char *` string crosses an API boundary any more — the only
        remaining ones are printf format strings, the FDT blob (NUL-terminated by
        spec) and `sys_write`'s buffer pointer (which carries a length).
- [ ] Makefile cleanups
  - [x] Dedup stuff between the sub-Makefiles like compiler flags (`-O2 -g -std=c11` should go into the common config, and lets incr. to `c23`).
  - [x] Use the root `build/` for everything, even generated testsuite stuff and the userspace testing tools for wasm.
  - [ ] In a new `utils/` directory add helper python scripts for the more complex parts like testsuite stuff, config management,
        and as helper scripts for stuff like the static analysis. I do not want these inline python invocations like for
        `TIDY_FILES` in the Makefile. Whatever can be done with Dhall should be using that.
  - [x] Strict compile flags.
  - [ ] Any other drive-by cleanups/deduplications/fixes.
- [ ] Addressing of `FIXME`/`TODO` comments I left in the sources.
- [x] Use clang `-Wthread-safety`/`__attribute__((capability("mutex")))`/`__attribute__((acquire_capability()))`/`__attribute__((guarded_by(lock_instance)))`/...
      (with wrapper macros) everywhere (default enabled and enforced as error).
      Kernel-wide done: MOOSK_* wrapper macros in lib/moosk/moosk/attrs.hh, -Wthread-safety
      in kernel flags (enforced via -Werror); spinlock/sleep_lock/sched_lock annotated,
      sched_guard is scoped_lockable, task/waitq/list fields guarded_by(sched_lock),
      con_tx_lock/unlock + p9_lock/unlock + mm_lock/unlock propagate the capability;
      boot/IRQ/tripwire paths marked MOOSK_NO_TSA (runtime tripwires stay the backstop).
      - [x] Enable for the userspace lib/builds too (annotations already shared).
        Already the case: `userFlags`/`libFlags` in configs/moosk/ctx.dhall carry
        `-Wthread-safety` and `-Werror` is in the shared `warnflags`.
- [ ] Shell improvements
  - [x] `cd` works strangely, and I think using arrow keys breaks command parsing (`moosk: unknown command 'bye'`).
  - [x] Show the CWD in the prompt.
  - [x] Any other drive-by cleanups/deduplications/fixes
  - [x] Instead of random hex escape code sequences in `user/snake`, one shared set of definitions/helpers/... for terminal interactions (including color codes).
- [ ] General Kernel Stuff
  - [x] Use different addr. space identifiers on RV64 for context switches.
        Each user aspace gets a unique 16-bit ASID (satp 44..59, wrap = one full sfence.vma in
        `aspace_create`); kernel-map leaves are now PTE_G, so `task_switch`/`aspace_switch` load
        satp with NO sfence.vma (rv64 switch.S: `csrw satp, a2`). arm64/x86_64 unchanged.
  - [ ] Allow running (optionally) WASM apps in user-space (still WASI iface).
  - [x] Extend (shared and per-space parts of) `lib/moosk`, and move the common headers out of `kernel/include` into `lib/moosk`.
        The kernel include dir. can be removed completely, even the error codes and syscall IDs should be in `lib/moosk`.
  - [x] Add syscall function to run another task binary (no fork or exec individually, only both at once).
        `spawn`/`wait` syscalls (IDs 19/20): a user task loads and runs another user ELF as a child task and
        collects its exit code by numeric task id (`moosk_spawn`/`moosk_wait` in `lib/moosk/moosk/syscall.hh`).
  - [x] For the arch. specific stuff like the HAL or the `mach_*` functions there should be a common header,
        with arch specific impls. (lowers the risk of depending on arch specific impl. details).
- [ ] WASM
  - [x] Rust rewrite done (wasm/ crate, nostd lib + host cli.rs; C engine deleted): one `JITBackend`
        emitter trait per arch (arm64 + rv64), all JIT driving logic shared in jit.rs.
  - [x] Simple basic optimizations (target-independent table-driven):
        const-immediate fusion for `x; const; binop` (right-const) and `const; x; comm-binop`
        (left-const, commutative ops only), compile-time fold of `const; const; binop`,
        native i32/i64.popcnt (was a helper call per op); measured with wasm/tests/bench.py.
  - [x] Move to WASI Preview 2 (pragmatic core-module surface: `wasi:cli/*` +
        `wasi:filesystem/*` host imports resolvable alongside preview1, sharing
        one backend; the full component model is still open). The p2 filesystem
        surface covers path-open (CREAT/EXCL/TRUNC/DIRECTORY), fd-read/write/
        seek/close, fd-readdir, fd/path-filestat-get, path-create-directory/
        unlink-file/remove-directory/rename, and directory fds from path-open
        work as dirfds (multiple preopens beyond fd 3 = "/").
  - [ ] Any other drive-by cleanups/deduplications/fixes
- [x] Subagent-based review (and fixing) of coding style in the repo based on what is described in this file and memories
      (rounds 1-3 done; durable findings consolidated into ~/dev/memories, per-round reports in moos/scratch/r*-*.md).
- [ ] Testsuite improvements
  - [x] Slight directory restructuring: test/ renamed to tests/, all lit tests
        under it in per-area subdirs (kernel/, wasm/, dhallx/, fat32/), single
        root tests/lit.cfg.py, per-crate lit driver = one #[test] in cli.rs.
        (utils/ shared helper dir + wasm-suite-jit removal still open)
  - [x] No shell scripts like `test/run.sh`, instead: python util scripts that are easer to read.
        Also I don't like `build/testenv` beeing a custom non-self-explanatory file, use dhall or json and python helper scripts.
  - [ ] Improved coverage (fewer, longer/bigger tests are my preference, as in one test testing multiple related things in sequence).
- [x] Move `../dhall` into `./dhallx` (dhallx/ is the in-tree Dhall impl.; the root Makefile builds it with cargo into `build/dhallx` and all config generation + utils/dhallconf.py use it instead of an external `dhall` binary; dhall-lang submodule lives at `dhallx/dhall-lang`)
- [x] Replace `wasm` by a nostd rust lib (wasm/ crate, kernel links the staticlib, `run-wasm` runs in-kernel) with a host CLI tool (build/wasm/debug/moos-wasm) to test from userspace.
- [x] Add a memory leak detection mechanism (MOOSK_DEBUG heap registry in
      lib/moosk/alloc.cc + `heap`/`heap top` shell command; test/heap.test
      checks outstanding allocs return to baseline across a workload).

Features still to be planned out in more detail and implemented:

- [ ] A central configuration system
  - [x] Inspectable via shell, exposed through the syscall API a bit like sysctrl.
  - [x] Also for static stuff like what drivers to even link in (so basically Kconfig for the linux kernel).
  - [x] Also for stuff like scheduler tick rate etc.
  - [x] Static/Kernel-compile-time parts of this managed in Dhall, with inheritance/specialization via Dhall.
  - [x] Device trees also extended/generated via Dhall?
  - [x] Something (maybe a python helper script) generates a C header from the Dhall config.
  - [ ] I want basically everything configurable via that!
    (round r4: the hard-coded kernel constants inventory lives in the dhall
    `limits` groups — buffer sizes, queue depths, caps — emitted to
    config.def as MOOSK_CFG_* + cfg:: constexprs and listed read-only by the
    `config` shell cmd; subsystems adopt the cfg:: knobs incrementally)
- [ ] SMP (multicore support, all architectures)
  - [x] RV64 (QEMU virt): works at -smp 1/2/3/4 (the rare -smp 4 shell wedge
        investigated 2026-11-09 no longer reproduces). Boot hart may be any
        hart (SBI HSM hart_start, per-cpu boot stacks, per-hart PLIC
        S-contexts, sPI resched IPIs). OpenSBI clobbers tp/sscratch on
        every ecall: always use the sbi_ecall wrapper (which also saves
       /restores them AND runs with irqs off — the restore window is
        otherwise a trap entry with a garbage per-cpu pointer).
  - [x] The same kernel build should work under HVF and TCG.
  - [x] Initial design to be kept simple.
  - [x] A big fat kernel lock for the scheduler and any code in the kernel like interrupt handlers.
        (BKL: held by running kernel tasks, taken by U-mode traps,
        dropped/re-taken across every task switch; ISRs and idle tasks
        stay BKL-free. Idle tasks must never block on a waitq: they
        would be woken onto the shared ready list and run elsewhere.)
  - [x] Simple round-robin scheduler, with one single task queue shared for all CPUs (only the idle task being CPU specific).
        (Pick skips tasks whose context is not yet saved: saved=false
        until task_switch stores a fresh ->sp; see sched.cc.)
  - [x] I would be fine with the boot hart getting all external I/O interrupts for now.
  - [x] Lock discipline, enforced by permanent asserts (they panic, never
        deadlock: panic prints via the arch earlycon only):
        - rv64 builds with -ffixed-x4: x4/tp holds &cpus[cpu]; without it
          the compiler treats tp as a normal register (this_cpu() garbage).
        - trap_entry tripwires: tp must be &cpus[i] at entry (before any
          frame store — a poisoned sscratch would build the frame on a
          user page) and at exit (the C handler corrupted it otherwise);
          the S-mode path must NOT reload tp from sscratch (which holds
          the USER sp during a U-origin handler).
        - sched_lock: never recursive, never with irqs enabled, per-cpu
          depth tracked (sched_guard); malloc/free NEVER under sched_lock
          or inside an irq (the buddy lock inverts against task-context
          allocators — enforced via the moosk_alloc_may_alloc_check hook).
        - vserial_isr acks FIRST: a level-triggered line that is not
          acked re-raises forever (interrupt storm, total livelock).
  - [x] Sync. primitives like mutexes and condition variables for tasks (both kernel tasks and user-space ones through the syscall interface).
        Kernel tasks: `sleep_lock` (waitq mutex) + `sched_wait_until` for condvars. User-space: futex syscalls
        (`MOOSK_SYS_FUTEX_WAIT/WAKE` 21/22, keyed by (aspace, word addr), value check + enqueue in one sched_lock
        section, optional timeout via the tick path) + `moosk::Mutex`/`moosk::Condvar` in `lib/moosk/moosk/sync.hh`;
        `tests/kernel/sync.test`. Threads (shared aspace) are still open, so the cross-thread wake path is
        covered only via the timeout/EAGAIN paths today.
  - [x] arm64 SMP (QEMU virt, GICv3: PSCI CPU_ON, per-cpu redistributor,
        SGI resched IPI, tpidr_el1 per-cpu register, BKL trap hooks).
  - [x] x86_64 SMP (QEMU pc: INIT-SIPI-SIPI to a trampoline at physical
        0x8000, per-cpu GDT/TSS, LAPIC per AP, resched IPI via ICR fixed
        vector 0x21; per-cpu pointer at %gs:0 via IA32_GS_BASE; works
        at -smp 1/2/4, smp.test x86_64 leg green).
  - [x] Blocking: `sched_wait_until` = atomic check+enqueue (no lost
        wakeups vs cross-hart ISRs); all waitq users must use it, never
        check-then-`sched_wait` in separate sections.
  - [x] arm64 -smp 4 console interleaving (2026-11-14): the tx lock was
        never broken — a byte-level probe found no split line in the whole
        arm64 suite, 30+ smp.test runs, 20 boot-only -smp 4 runs and a
        two-shell stress. The real defects were that `con_puts` had no
        tx-region tripwire at all (silent interleave instead of a panic),
        that a region is ONE call so multi-call lines (panic, `sched`'s
        ready list, `rng`'s hex dump) were never atomic, and that arm64
        PL011 skipped the TX-completion wait in trap context, so every
        user-task `write()` busy-polled the fifo instead of sleeping.
        Remaining, by design: the echoed input line is one `con_putc` per
        character and multi-line command output is one region per line.
        Faults are LOUD (panics with per-cpu dumps) instead of silent
        wedges.
  - [x] `printk` always targets `console_boot()` — a documented limitation,
        not a bug. A second shell's kernel log (`pr_dbg`/`pr_err`) lands on
        the FIRST shell's terminal, which is fine: kernel logs belong on the
        boot console. What must NOT leak is a shell's own command output, and
        that does not, because `sh_printf(con, ...)` takes the shell's own
        console. (Interleaving is a separate, solved problem — see above.)
- [ ] Improved Tasks (slowly going in the POSIX direction)
  - [x] Tasks that can share a memory space (basically threads).
        `MOOSK_SYS_THREAD_CREATE` (23): a task in the caller's address space with a caller-mmap'd
        user stack; entry gets its arg in a0; join via WAIT. aspace ownership: only the creating
        task owns the tables (`owns_aspace`), `sched_aspace_handoff` passes ownership to a live
        sharer on exit. Futexes are keyed by aspace, so Mutex/Condvar work across threads
        (`tests/kernel/sync.test`). v1: fd table/cwd/env stay per-task.
  - [x] Task "inheritance" of the default console, current working directory, etc.
        (`task_create_user` copies cwd into `init_cwd`, env via `task_env_inherit`, and the console via
        `t->con = sched_con()` — fd 0-2 resolve through `sched_con()`). Proven two levels deep through
        the spawn syscall by `tests/kernel/spawn.test`.)
  - [x] Tasks get/inherit env. variables. (`struct task::env` = growable
        `moosk::buf<task_env>` of owning `moosk::string` pairs, inherited on
        spawn, seeded from dhall `extra`; shell `env`/`env -u` +
        MOOSK_SYS_ENV_GET/SET/LIST.)
  - [x] A basic super simple capability system. Per-task `caps` mask (`MOOSK_CAP_*` in moosk.hh),
        inherited on spawn/thread (kernel tasks hold all), checked by SPAWN (CAP_SPAWN) and
        THREAD_CREATE (CAP_THREAD), irreversibly droppable via `MOOSK_SYS_CAP_DROP` (25) +
        readable via CAP_GET (24); `tests/kernel/task-attrs.test`.
  - [x] The kernel-space shells and kernel-space WASM tasks are all also just tasks (that happen to run in kernel-space).
        One creation path for every task kind (task_create_base + task_start/task_start_user_locked in sched.cc);
        kmain just task_create's the shell tasks, and run-wasm spawns a plain "wasm" task (task_create_held +
        sched_wait_task, foreground like `run`) instead of running the guest inline in the shell task.
- [ ] More WASI, more syscalls.
  - [ ] To be decided which WASI parts and syscalls exactly...
  - [x] Unix-like pipes, but moosk-style: an impl. of the console read/write as files —
        `MOOSK_SYS_PIPE` (26) returns a read fd + write fd (4 KiB ring + waitqs, console-rx pattern,
        EOF on last writer close, EPIPE on no readers; kernel/fs/pipe.cc) and `MOOSK_SYS_SPAWN2` (27)
        dups the caller's fds into the child as fds 3/4 (vfs_ops `dup`), so a parent talks to its
        children over pipe fds (`tests/kernel/pipe.test`). v1: child fds 3/4, not stdio 0/1.
- [ ] More WASM features.
  - [ ] Whatever is still missing test-suite wise.
  - [x] WASM memory management related ops (bulk-memory encodings fixed per spec:
        memory.fill = 0xFC 0x0B + one memidx, data.drop = 0xFC 0x09 + dataidx only;
        memory.copy/init memidx bytes validated; table inline-init exprs decoded,
        validated and applied).
  - [x] Floating-Point support (via hard float, all 3 arches incl. in-kernel WASM; FP regs saved/restored on traps/interrupts/task-switches).
- [x] VirtIO RNG (drivers/virtio/vrng.cc, `rng` shell cmd, test/rng.test;
      WASI random_get now uses it when present, xorshift HACK as fallback).
- [x] A proper FS
  - [x] FAT32 (read+write, 8.3) via the generic Rust crate lib/fs (moos-fs),
        on a block device layer (kernel/drivers/block) with virtio-blk
        (kernel/drivers/virtio/vblk.cc); kernel VFS glue kernel/fs/rust.cc
        (`mountfs`), host FUSE CLI `moos-fs mount <img> <mnt>` (macFUSE).
        ext2 later in the same crate. tests/kernel/fat32.test + tests/fat32/.
  - [x] FAT16 (read+write, 8.3) in the same crate (lib/fs/fat16.rs, auto-detected
        by cluster count; host CLI `mkfs-fat16`); tests/fat16/ incl. fsck_msdos
        cross-check.
  - [ ] Not just 9p, but still something simple, ISO9660, ...? (9p stays; FAT16/32 + ext2 done)
  - [x] On top of a block device layer (which itself may just be VirtIO).
  - [ ] Unix-like mounting of FSes into a existing tree, a better VFS abstraction.
  - [x] TmpFS support. In-memory VFS backend (`kernel/fs/tmpfs.cc`, node tree + growable
        `moosk::buf<char>` payloads, sleep_lock-guarded), auto-mounted at `/tmp`; the VFS mount
        table already does longest-prefix unix-style mounting.
  - [x] Don't use simple string paths, instead track something like VFS nodes.
        Landed incrementally (feat/vfs-nodes): `vfs_node` + `vfs_lookup`/`vfs_node_release`;
        open/stat resolve through nodes and fds hold the node (tmpfs `tnode*`, 9p fid).
        Remaining: mount points as nodes in the resolution walk (the mount table is
        still longest-prefix string match), cwd as a node, and a handle API in lib/fs
        so rust-fs nodes are real identities instead of resolved paths.
- [x] VirtIO Networking (SSHing in is the goal)
  - [x] virtio-net driver (drivers/virtio/vnet.cc, `drivers.net` dhall flag) +
        minimal net stack (kernel/net.cc: Ethernet/ARP/IPv4/ICMP/UDP, shell
        `net` cmd: status/addr/arp/ping/udpecho/udp) + tests/kernel/net.test on
        QEMU user networking (all 3 arches). TCP via smoltcp 0.14 (lib/net
        nostd crate behind kernel/net.* ops; `net tcp connect|listen|echo|
        send|recv|close`, tests/kernel/tcp.test over QEMU slirp).
  - [x] SSH server: in-kernel dropbear (deps/dropbear submodule, kernel/sshd/,
        `sshd [port]` shell cmd, password auth moos/moos, exec channels run a
        fixed in-kernel command); scripted ssh-login lit test over QEMU slirp
        hostfwd (tests/kernel/ssh.test, arm64).
- [ ] Rust integration
  - [x] Rust bindings to the moosk syscall iface.
        (`lib/moos-rs` crate: per-arch `syscall4` asm stubs + a thin safe API
        over the full MOOSK_SYS_* surface in `syscall.rs`; `StrRef` matches
        the 16-byte `moosk::strref` ABI.)
  - [x] Rust nostd user-space support.
        (`lib/moos-rs` feature `user`: `_start` with the crt0.S stack ABI,
        panic handler, bump global allocator over the mmap syscall; the
        `hello-rs` example ELF is built per variant by duild and run by
        `tests/kernel/rust-user.test` on all 3 arches.)
- [x] VirtIO GPU support (2D framebuffer only, no virgl/3D): drivers/virtio/vgpu.cc
      + `fb` shell cmd (aarch64/rv64 mmio; x86_64 pci deferred), dhall `drivers.gpu`.
      WASM apps render via the `moos.*` host module (fb_map/fb_dims/fb_flush, wasm crate
      + kernel/wasm.cc); user/snake-wasm = C snake on the fb, user/gol-wasm = C Game of
      Life on the fb (clang wasm32 backend, deterministic fixed-seed pattern).
      tests/kernel/gpu.test + tests/kernel/gol.test (headless monitor screendump + pixel
      FileCheck).
  - [x] Game of life or so as another userspace/wasm app on the framebuffer
        (user/gol-wasm, `make gol`, tests/kernel/gol.test)
- [x] QuickJS based JS tasks
      (kernel-space `run-js <file.js>` via the vendored quickjs-ng core in
      `kernel/quickjs/` + libc-shim/libm shims; rv64/arm64 only, x86_64 is
      -mno-sse/-msoft-float; `tests/kernel/quickjs.test`.)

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
