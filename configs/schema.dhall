-- schema.dhall — fixed, typed structure of a moosk target configuration.
-- Every configs/<target>.dhall is type-checked against this (via a
-- `: ./schema.dhall` annotation), so the shape below is the contract.
-- Arbitrary key/value pairs live in `extra` (also the shape of the
-- per-task env-like config namespace).
let KeyValue = { key : Text, value : Text }

let ArchDts = (./dts-types.dhall).ArchDts

in  { toolchain :
        { linux : Text
        , -- clang-format is NOT part of the LLVM build tree we use for the
          -- compiler (it is a separate Homebrew formula), so it gets its own
          -- path instead of being derived from LLVM_BINDIR.
          clang_format : Text
        , -- Host C++ driver for the tests/moosk header tests. Must be the
          -- clang++ spelling: the driver picks C++ mode (and links libc++)
          -- from argv[0], so plain `clang` leaves operator new undefined.
          host_cxx : Text
        , -- Rust toolchain for the wasm/ crate: cargo/rustc binaries plus the
          -- nostd target triple used when building the rlib for the kernel
          -- ("" = host default, used for the host CLI tool)
          rust :
            { cargo : Text
            , rustc : Text
            , target : Text
            }
        }
    , build : { opt : Text, debug : Bool }
    , arch : Text
    , archflags : List Text
    , ldarchflags : List Text
    , qemu :
        { binary : Text
        , mem : Text
        , smp : Natural
        , -- machine/device flags, one argv element each; -smp and -m are
          -- rendered from the fields above, and the image arguments live in
          -- kernelArgs so the interactive targets can vary them
          flags : List Text
        , -- the arguments that point QEMU at the built image; `$(BUILD)` is
          -- substituted with the variant's build dir by duild and left alone
          -- by make (which expands it itself)
          kernelArgs : List Text
        , -- the interactive second shell (virtconsole on a host socket)
          vserialflags : List Text
        }
    , -- fine-grained, per-driver link switches (each maps to specific sources)
      drivers :
        { uart_ns16550a : Bool
        , uart_ns16550a_pio : Bool
        , uart_pl011 : Bool
        , virtio : Bool
        , virtio_mmio : Bool
        , virtio_pci : Bool
        , vserial : Bool
        , rng : Bool
        , p9 : Bool
        , block : Bool
        , virtio_blk : Bool
        , rust_fs : Bool
        , gpu : Bool
        , kbd : Bool
        }
    , sched : { tick_hz : Natural }
    , -- kernel runtime behavior switches
      kernel : { shell2 : Bool }
    , -- structured device tree (rendered to dts text by configs/dts.dhall)
      dev :
        { -- arch-specific dts scaffolding (cpus, interrupt controller)
          archdts : ArchDts
        , model : Text
        , -- addresses/sizes are Naturals written as hex literals (dhallx 0x..
          -- extension); irq is the typed cell list (PLIC: [n], GIC: [t n f])
          memory_base : Natural
        , memory_size : Natural
        , uart :
            { compatible : Text
            , base : Natural
            , size : Natural
            , irq : List Natural
            , clock : Natural
            }
        , -- virtio-mmio transports (empty on x86: virtio-pci there)
          virtio : List { base : Natural, size : Natural, irq : List Natural }
        , earlycon : Optional Text
        , stdout : Text
        }
    , extra : List KeyValue
    }
