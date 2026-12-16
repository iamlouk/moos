# host/ — the moos(k) host runner (`moos-host`)

Boot-loads the arm64 bare-metal moosk kernel image **in-process on an arm64
host** (no QEMU): one pthread per emulated hart, SIGPROF timeslices delivered
as timer IRQs at any instruction boundary, signal-based IPIs, a
synthesized DTB, the direct hostfs device (or an emulated virtio-9p device
backed by a 9p server with `--9p`), and the PL011 console on host
stdin/stdout.

```
moos-host [--kernel build/aarch64-qemu/moosk] [--share DIR] [--cpus N] [--no-threads] [--9p] [--bootargs STR]
```

The runner exits 0 when the guest powers off (PSCI SYSTEM_OFF carries no exit
code) and non-zero when it could not load or boot the image.

## Map

- `cli.rs`, `lib.rs` — CLI and crate root (flat, like wasm/).
- `dtb.rs` — the synthesized FDT blob for the emulated QEMU-virt-style
  machine (cpus, memory, GIC, PL011 UART, virtio-mmio transports).
- `elf.rs` — kernel ELF loader (segments + symtab) feeding the C++ side.
- `p9proto.rs`, `p9fs.rs`, `p9pass.rs`, `p9srv.rs` — the vendored 9P2000.L
  codec, the `Fs` trait, its passthrough backend and the in-process server
  serving `--share`; called from the emulated virtio-9p device.
- `duild.dhall` — the `moos-host` cargo CLI (shared `build/host/host/`) plus
  the `bmLib` edge compiling the machine emulation below.
- `../kernel/arch/host/` — the host machine emulation the kernel runs on:
  `host-harts.cc` (pthread per hart, per-hart SIGPROF timeslice timer,
  SIGUSR1 resched IPI, condvar idle), `host-trap.cc` (signal-based trap
  emulation: arm64 sysreg/instruction decode, exception entry/eret, MMIO
  and page-fault dispatch), `host-devices.cc`, `host-virtio.cc` and
  `host-user.cc` (RAM map, ELF load, PL011, GIC-lite, virtio-mmio + 9p,
  hostfs, user-mode guests).
- the booted image is the plain `aarch64-qemu` variant
  (`build/aarch64-qemu/moosk`, built with hostfs + host console), not a
  separate host variant.
