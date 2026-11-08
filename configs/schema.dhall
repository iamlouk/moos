-- schema.dhall — fixed, typed structure of a moosk target configuration.
-- Every configs/<target>.dhall is type-checked against this (via a
-- `: ./schema.dhall` annotation), so the shape below is the contract.
-- Arbitrary key/value pairs live in `extra` (also the shape of the
-- per-task env-like config namespace).
let KeyValue = { key : Text, value : Text }

in  { toolchain : { llvm_prefix : Text, llvm_build : Text, linux : Text }
    , build : { opt : Text, debug : Bool }
    , arch : Text
    , archflags : Text
    , ldarchflags : Text
    , qemu :
        { binary : Text
        , mem : Text
        , smp : Natural
        , flags : Text
        , vserialflags : Optional Text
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
        }
    , sched : { tick_hz : Natural }
    , -- structured device tree (rendered to dts text by configs/dts.dhall);
      -- hex numbers are bare Text ("10000000", rendered with 0x in reg), irq is the verbatim cell list body
      dev :
        { -- arch-specific dts scaffolding (cpus, interrupt controller), a dhall
          -- text block in the per-target file
          -- TODO: Use a typed union or Optionals or whatever instead of just a raw string.
          archdts : Text
        , model : Text
          -- TODO: Why are the addresses here not Natural? Change that if possible or explain why.
        , memory_base : Text
        , memory_size : Text
        , uart :
            { compatible : Text
            , base : Text
            , size : Text
            , irq : Text
            , clock : Natural
            }
        , -- virtio-mmio transports (empty on x86: virtio-pci there)
          virtio : List { base : Text, size : Text, irq : Text }
        , earlycon : Optional Text
        , stdout : Text
        }
    , extra : List KeyValue
    }
