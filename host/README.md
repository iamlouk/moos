# host/ — the moos(k) host runner (`moos-host`)

A host program that loads and runs moosk guest binaries **in-process in host
user space**, reusing moosk-as-OS: the kernel/lib subset is compiled for the
host (`MOOSK_HOSTED`) and linked into the runner, so guests run against the
real `sys_call`/VFS/ELF-loader code — no QEMU.

```
moos-host boot                          # boot the hosted core + self-check
moos-host run <guest> [args...]         # run a .wasm or moosk ELF guest
moos-host run <guest.wasm> --backend jit
```

The process exit code is the guest's exit code.

## Layout

- `cli.rs`, `lib.rs` — CLI and crate root (flat, like wasm/).
- `hosted.rs` — FFI to the hosted core + the special FDT blob the runner
  builds + guest ELF symtab patching.
- `vfswasi.rs` — WASI backend for WASM guests over the **hosted moosk VFS**
  (path-open/fd-read/fd-write go through the hosted syscall layer; preopen
  dir = `/share` = the runner's CWD). `wasi.rs` is the plain stdio backend.
- `build.rs` — compiles `glue/` + the kernel/lib subset with the host
  clang++ into `libmoos_host_core.a`.
- `glue/` — the "host machine": `hal_arch.hh`/`trapframe.hh`/`config.def`
  (host arch shims picked up via `-I glue`), `host-machine.cc` (hal over host
  mmap with pa==va identity, 1 cpu, host timer, buddy arenas from host mmap,
  earlycon on stderr), `host-sched.cc` (single-task sched shim; task exit
  unwinds via longjmp into the runner-driven wait), `host-console.cc`
  (host-pipe `uart_ops` + `hostfs`, a vfs backend mapping a host dir — the
  9p-share equivalent), `host-core.{hh,cc}` (the extern "C" API), and the
  host-guest bits (`guest-crt0.S`, `guest-rt.cc`, `guest.ld`).
- `duild.dhall` — the magic host target: the `moos-host` cargo CLI (shared
  `build/host/host/`) and the host-arch guest ELF (`build/host/guest/tests.elf`,
  user/tests built for the host triple at the hosted user-window base).

## Hosted core model

- The runner builds a small FDT blob (hosted.rs `DtbBuilder`) and calls
  `moos_host_boot`: dtb parse, platform view, host-pipe console, tmpfs at
  `/tmp`, init task. The runner mounts the CWD at `/share` (hostfs).
- User VAs are real host addresses: under `MOOSK_HOSTED` the user window is
  rebased to `0x100000000000` (macOS arm64 only allows `MAP_FIXED` in the
  high range, 16 KiB pages, W^X), `hal::page_size` is 16 KiB, and
  `uvirt_check` is a no-op (one in-process address space). Text pages are
  mapped RW while the loader fills them, then flipped R|X
  (`host_finish_exec`).
- Each ELF load gets a randomized 2 MiB-aligned base delta inside the window
  (`hal::host_next_load_delta`, stored as `task::uva_delta`), so nested or
  duplicate guest spawns in the shared address space map fresh pages instead
  of remapping each other. The runner patches the guest trampoline slot at
  `sym + delta` (`moos_host_load_delta`).
- ELF guests run with the host calling convention; their syscalls go through
  a trampoline (`MOOSK_HOST_GUEST` in lib/moosk `syscall.hh`, checked before
  the arch branches) into `moos_host_syscall` → `sys_call`. Guest exit
  longjmps back into the runner's wait (reentrant stack).
- WASM guests run through the wasm/ crate (path dep), JIT on arm64 hosts.

## Known limitations

- WASI p2 `fd-readdir` is not wired in the wasm crate yet; the plumbing
  exists end-to-end (MOOSK_SYS_READDIR over the hosted VFS, directory
  path-open via VFS_O_DIRECTORY), so a p2 guest can already open a
  directory and seek files (MOOSK_SYS_SEEK → WASI fd-seek).
- Nested spawn of a DIFFERENT guest ELF still patches the trampoline slot
  of the top-level guest's symtab; same-ELF nested/duplicate spawns work
  (each load gets its own randomized base inside the user window).
- The hosted core is single-threaded/cooperative (one task context).

## Tests

`tests/host/`: `boot.test` (hosted boot + tmpfs round-trip + SYS_SEEK/
SYS_READDIR self-check), `run-elf.test` (ELF guest: hello/cat over
/share/tmpfs/stat, nested spawn of the same ELF, error paths),
`run-wasm.test` (WASM hello/args, p2 fs guest + p2 fd-seek guest over the
moosk VFS, non-guest error). Driven via `%moos-host` / `%{moos-host-guest}`
lit substitutions; part of `check-lit`.
