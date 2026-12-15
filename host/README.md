# host/ — the moos(k) host runner (`moos-host`)

Runs moosk WASM and host-arch moosk user ELF guests **in-process on the
host** (no QEMU): the kernel/lib subset is compiled for the host
(`-DMOOSK_HOSTED`) and linked into the runner.

```
moos-host boot                          # boot the hosted core + self-check
moos-host run <guest> [args...]         # run a .wasm or moosk ELF guest
```

The process exit code is the guest's exit code.

## Map

- `cli.rs`, `lib.rs` — CLI and crate root (flat, like wasm/).
- `hosted.rs` — FFI to the hosted core + the runner-built FDT blob + guest
  ELF symtab patching.
- `vfswasi.rs` — WASI backend over the **hosted moosk VFS** (preopen dir =
  `/share` = the runner's CWD); `wasi.rs` — plain stdio backend.
- `build.rs` — compiles the hosted core (the `kernel/arch/host` host machine
  + the kernel/lib subset) with the host clang++ into `libmoos_host_core.a`.
- `duild.dhall` — the magic host target: the `moos-host` cargo CLI (shared
  `build/host/host/`) and the host-arch guest ELF (`build/host/guest/tests.elf`).
- `../kernel/arch/host/` — the "host machine" the hosted core runs on:
  `hal_arch.hh`/`trapframe.hh`/`config.def` (host arch shims picked up via
  `-I`), `host-trapframe.{hh,cc}` (generic host trapframe skeleton for the
  pthread-per-hart rework), `host-machine.cc` (hal over host mmap, one cpu,
  earlycon on stderr), `host-sched.cc` (single-task sched shim),
  `host-console.cc` (host-pipe console + hostfs, the 9p-share equivalent),
  `host-core.{hh,cc}` (the extern "C" API), and the host-guest bits
  (`guest-crt0.S`, `guest-rt.cc`, `guest.ld`).

## Tests

`tests/host/` (`boot.test`, `run-elf.test`, `run-wasm.test`), driven via the
`%moos-host` / `%{moos-host-guest}` lit substitutions; part of `check-lit`.
