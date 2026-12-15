-- host/duild.dhall — the moos(k) host runner crate: the `moos-host` CLI, a
-- host tool like the wasm/ and lib/fs/ CLIs (variant-independent, shared by
-- every variant's graph, CARGO_TARGET_DIR = build/host/host). The CLI
-- boot-loads the arm64 bare-metal moosk kernel in-process on an arm64 host;
-- the machine emulation (pthread per hart, signal traps, MMIO devices) lives
-- in kernel/arch/host/*.cc and is compiled by the bmLib edge below into a
-- static archive the cargo binary links.
let C = ../configs/moosk/ctx.dhall
let duild = ../utils/duild/duild.dhall
let append = C.append
in
   λ(ctx : C.Ctx) ->
     let inputs =
           C.append Text
             (C.globAll
               [ "host/*.rs"
               , "host/ninep/*.rs"
               , "host/Cargo.toml"
               , "host/Cargo.lock"
               , "kernel/arch/host/*.cc"
               , "kernel/arch/host/*.hh"
               ]) ([] : List Text)
     let host = C.hostCargo ctx "host" "../host/host"
     let cliBase =
           C.cargoTarget host (duild.cargoArtifact host "moos-host") inputs
             (duild.cargoArtifact host "moos-host") "moos-host"
     in { targets = [cliBase], cli = cliBase }
