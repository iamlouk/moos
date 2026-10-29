-- schema.dhall — fixed, typed structure of a moosk target configuration.
-- Every configs/<target>.dhall is type-checked against this (via a
-- `: ./schema.dhall` annotation), so the shape below is the contract.
-- Arbitrary key/value pairs live in `extra` (also the shape of the
-- per-task env-like config namespace).
let KeyValue = { key : Text, value : Text }

in
{
  toolchain : {
    llvm_prefix : Text,
    llvm_build : Text,
    linux : Text,
  },
  build : {
    opt : Text,
    debug : Bool,
  },
  arch : Text,
  archflags : Text,
  ldarchflags : Text,
  qemu : {
    binary : Text,
    mem : Text,
    smp : Natural,
    flags : Text,
    vserialflags : Text,
  },
  drivers : {
    virtio : Bool,
    uart : Bool,
    p9 : Bool,
  },
  sched : {
    tick_hz : Natural,
  },
  extra : List KeyValue,
}
