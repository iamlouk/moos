# Round 4 track host-followups report (2026-12-15) — branch feat/host-followups

Worktree `scratch/wt-host-followups`. All three priority items landed; tests
green. Note on scope: the round file says "owns host/** + tests/host/**", but
task 1 (fd_seek/readdir) and task 2 (per-guest base) physically require
additive changes in the shared syscall/loader code — `kernel/syscall.cc`,
`kernel/elf.cc`, `kernel/sched.hh`, `lib/moosk/moosk/syscall.hh` — none of
which any other round-4 track owns (config-all: configs/+kernel/config;
fb-gol: user/gol-wasm; wasi2-fs: wasm/+kernel/wasm.cc+minimal kernel/vfs.cc).
All kernel-side changes are additive (new syscall ids 28/29, MOOSK_HOSTED
ifdefs); `tests/lit.cfg.py` got a one-line exclude for the new fixture wat.

## What landed

1. **fd_seek + readdir syscalls** (`7e4d4be`, `744ae1c`)
   - `MOOSK_SYS_SEEK 28` / `MOOSK_SYS_READDIR 29` + `moosk_seek`/`moosk_readdir`
     wrappers. `sys_seek` repositions `ufd->pos` (which read/write consume);
     SEEK_END via `vfs_fstat`; bad whence / negative result → EINVAL.
     `sys_readdir` wraps `vfs_readdir` with user-pointer checks.
   - hostfs: real errno mapping (`host_errno()`, was blanket ENOENT/EIO) and
     `VFS_O_DIRECTORY` passthrough.
   - `vfswasi.rs`: WASI p2 `fd-seek` now works (WASI whence == linux SEEK_* ==
     MOOSK_SEEK_*); directory `path-open` succeeds via O_DIRECTORY (p2
     fd-readdir op itself is the wasi2-fs track's wasm-crate work).
   - Tests: `boot.test` self-check does write/seek SET/read/seek END + readdir
     over /tmp; `run-wasm.test` + `wasi-seek.wat` cover p2 fd-seek end-to-end
     (prints "4567" from "0123456789").
2. **Per-guest base (nested/duplicate spawns)** (`b2bbb49`)
   - Under MOOSK_HOSTED each `elf_run` picks a randomized 2 MiB-aligned delta
     < 256 MiB (`hal::host_next_load_delta`, /dev/urandom + counter fallback)
     and maps segments/stack/entry at link-base+delta; `task::uva_delta`
     records it (mmap base follows); runner patches the guest trampoline slot
     at `sym + delta` (`moos_host_load_delta`).
   - Fixed two latent host-sched.cc bugs the nested path exposed:
     `-MOOSK_E*` double negation (MOOSK_E* are already negative — glue error
     returns were POSITIVE) and `in_guest` not restored across a nested
     `host_wait_task` (parent exit panicked).
   - Test: `run-elf.test` nested `spawn /share/tests.elf hello` (also verified
     depth-3 manually, 8/8 stable runs).
3. **UX** (`20834ef`): load errors print the errno name
   (`load failed: -2 (ENOENT)`), guest argv capped at 32 with a clear message;
   error-path tests pinned (`cat: open failed: -2`, missing-guest message).

## Verification

- `make all` green (all 3 variants; kernel-side additions compile into the
  real kernels too).
- `lit tests/host` 3/3; with `DUILD_BIN=build/duild/release/duild
  MOOS_HOST_CXX=/opt/homebrew/opt/llvm/bin/clang++`: `lit tests/duild
  tests/wasm tests/moosk tests/host tests/fat32 tests/ext2` → 27 passed,
  2 unsupported (macfuse/e2fsprogs env skips).
- QEMU smoke: `lit tests/kernel/boot.test tests/kernel/spawn.test
  tests/kernel/elf-bad.test tests/kernel/rust-user.test tests/kernel/wasm` →
  all pass. No QEMU left running (pgrep bracket trick checked).
- Host-load flake re-run: none observed; nested-spawn run repeated 8x green.

## Commits (main..feat/host-followups)

- 7e4d4be host-followups: add MOOSK_SYS_SEEK/MOOSK_SYS_READDIR syscalls, hostfs errno mapping
- 744ae1c host-followups: WASI p2 fd-seek + directory path-open over the hosted VFS
- b2bbb49 host-followups: per-guest-load base inside the hosted user window
- 20834ef host-followups: runner UX — errno names in load errors, argv cap

## Open findings

- p2 `fd-readdir` in the wasm crate remains (wasi2-fs track); plumbing done.
- Nested spawn of a *different* guest ELF still uses the top-level guest's
  symtab for the trampoline slot; same-ELF nesting works. True PIC guests
  would need relocation processing in elf.cc (currently EXEC-only, no
  relocs) — documented, not done.
- `tests/lit.cfg.py` got a one-line excludes entry for `wasi-seek.wat`
  (outside host/**, additive, no other track touches it this round).
