-- schema.dhall — fixed, typed structure of a moosk target configuration.
-- Every configs/<target>.dhall is type-checked against this (via a
-- `: ./schema.dhall` annotation), so the shape below is the contract.
-- Arbitrary key/value pairs live in `extra` (also the shape of the
-- per-task env-like config namespace).
let KeyValue = { key : Text, value : Text }
let ArchDts = (./dts-types.dhall).ArchDts
in
   { toolchain :
     { linux : Text
     , clang_format : Text
     -- exact version string of the pinned clang-format (see base.dhall).
     -- `make fmt-check`/`make fmt` run only when the clang_format binary
     -- reports exactly this version; otherwise they print a clear message
     -- and skip, so a Homebrew bump cannot silently change the canonical
     -- formatting of the tree.
     , clang_format_version : Text
     -- short commit of the dhallx source whose `--format` output is
     -- canonical for the committed dhall files (fmt-check-dhall skips with
     -- a message when the in-tree dhallx has moved past it)
     , dhallx_format : Text
     , host_cxx : Text
     , rust :
       { cargo : Text, rustc : Text, target : Text
       -- pinned rustfmt version (same verify-and-skip rule as
       -- clang_format_version): fmt-check-rust runs only when
       -- `cargo fmt --version` reports exactly this version
       , fmt_version : Text
       }
     }
   , build : { opt : Text, debug : Bool }
   , arch : Text
   , archflags : List Text
   , ldarchflags : List Text
   , qemu :
     -- clang-format is NOT part of the LLVM build tree we use for the
     -- compiler (it is a separate Homebrew formula), so it gets its own
     -- path instead of being derived from LLVM_BINDIR.
     -- Host C++ driver for the tests/moosk header tests. Must be the
     -- clang++ spelling: the driver picks C++ mode (and links libc++)
     -- from argv[0], so plain `clang` leaves operator new undefined.
     -- Rust toolchain for the wasm/ crate: cargo/rustc binaries plus the
     -- nostd target triple used when building the rlib for the kernel
     -- ("" = host default, used for the host CLI tool)
     { binary : Text
     , mem : Text
     , smp : Natural
     , flags : List Text
     , kernelArgs : List Text
     , vserialflags : List Text
     }
   , drivers :
     -- machine/device flags, one argv element each; -smp and -m are
     -- rendered from the fields above, and the image arguments live in
     -- kernelArgs so the interactive targets can vary them
     -- the arguments that point QEMU at the built image; `$(BUILD)` is
     -- substituted with the variant's build dir by duild and left alone
     -- by make (which expands it itself)
     -- the interactive second shell (virtconsole on a host socket)
     -- fine-grained, per-driver link switches (each maps to specific sources)
     { uart_ns16550a : Bool
     , uart_ns16550a_pio : Bool
     , uart_pl011 : Bool
     , virtio : Bool
     , virtio_mmio : Bool
     , virtio_pci : Bool
     , vserial : Bool
     , vrng : Bool
     , p9 : Bool
     , block : Bool
     , virtio_blk : Bool
     , rust_fs : Bool
     , gpu : Bool
     , kbd : Bool
     , net : Bool
     }
   , sched : { tick_hz : Natural }
   , kernel : { shell2 : Bool }
   , limits :
     -- compile-time resource caps, grouped by subsystem (inventory of the
     -- formerly hard-coded kernel constants, round r4). Each knob is
     -- emitted into config.def as MOOSK_CFG_<GROUP>_<NAME> plus one row of
     -- the moosk_cfg_static[] table, so it is visible (read-only) via the
     -- `config` shell cmd / CONFIG_GET; consumers adopt it via the cfg::
     -- constexprs in kernel/config.hh. Defaults match the old #defines.
     { fs :
       { pipe_size : Natural   -- pipe ring size in bytes (PIPE_SIZE)
       , p9_msize : Natural    -- 9p msize; also sizes the static tbuf/rbuf
       , p9_chunk : Natural   -- 9p max bytes per read/write
       , max_mounts : Natural -- VFS mount table size
       , max_fds : Natural     -- per-task fd table size (VFS_NOFILE)
       }
     , sched :
       { futex_buckets : Natural  -- futex waitq hash buckets
       , task_stack_kib : Natural -- kernel task stack size in KiB
       }
     , wasm :
       { max_args : Natural      -- wasm argv entries (WASM_MAX_ARGS)
       , max_arg_len : Natural   -- max length of one wasm arg
       , max_file_fds : Natural  -- open fds a wasm task may hold
       }
     , shell :
       { line_max : Natural  -- shell input line buffer
       , max_args : Natural  -- max words per shell command line
       }
     , net :
       { rx_bufs : Natural   -- virtio-net permanently posted rx buffers
       , tx_bufs : Natural   -- virtio-net tx frame buffers
       , arp_cache : Natural -- ARP cache entries
       }
     , con :
       { rx_ring : Natural  -- vserial rx ring entries
       , buf_size : Natural  -- vserial buffer size in bytes
       }
     , rng :
       { pool : Natural  -- entropy pool ring capacity
       , bufs : Natural   -- posted buffers max
       }
     }
   , dev :
     -- kernel runtime behavior switches
     -- structured device tree (rendered to dts text by configs/dts.dhall)
     -- arch-specific dts scaffolding (cpus, interrupt controller)
     { archdts : ArchDts
     , model : Text
     , memory_base : Natural
     , memory_size : Natural
     , uart :
       -- addresses/sizes are Naturals written as hex literals (dhallx 0x..
       -- extension); irq is the typed cell list (PLIC: [n], GIC: [t n f])
       { compatible : Text
       , base : Natural
       , size : Natural
       , irq : List Natural
       , clock : Natural
       }
     , virtio : List { base : Natural, size : Natural, irq : List Natural }
     , earlycon : Optional Text
     , stdout : Text
     }
   , extra : List KeyValue
   }
-- virtio-mmio transports (empty on x86: virtio-pci there)
