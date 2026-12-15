-- host/duild.dhall — the moos(k) host runner crate: the `moos-host` CLI,
-- a host tool like the wasm/ and lib/fs/ CLIs (variant-independent, shared
-- by every variant's graph, CARGO_TARGET_DIR = build/host/host). The guest
-- engine is a path dependency on wasm/, so its sources are inputs here too.
let C = ../configs/moosk/ctx.dhall
let duild = ../utils/duild/duild.dhall
in
   λ(ctx : C.Ctx) ->
     let inputs =
           C.append Text
             (C.globAll
               [ "host/*.rs"
               , "host/Cargo.toml"
               , "host/Cargo.lock"
               , "host/glue/*.cc"
               , "host/glue/*.hh"
               , "host/glue/arch/*.hh"
               , "wasm/*.rs"
               , "wasm/arch/*.rs"
               , "wasm/Cargo.toml"
               , "wasm/Cargo.lock"
               , "kernel/dtb.cc"
               , "kernel/printk.cc"
               , "kernel/console.cc"
               , "kernel/vfs.cc"
               , "kernel/elf.cc"
               , "kernel/syscall.cc"
               , "kernel/util.cc"
               , "kernel/fs/fs.cc"
               , "kernel/fs/tmpfs.cc"
               , "kernel/fs/pipe.cc"
               , "lib/moosk/string.cc"
               , "lib/moosk/printf.cc"
               , "lib/moosk/alloc.cc"
               , "lib/moosk/new.cc"
               ])
             ([] : List Text)
     let host = C.hostCargo ctx "host" "../host/host"
     let cliBase =
           C.cargoTarget host (duild.cargoArtifact host "moos-host") inputs
             (duild.cargoArtifact host "moos-host") "moos-host"
     -- build.rs compiles the host/glue C++ core with the same host clang++
     -- the header tests use
     let cli =
           cliBase //
             { env =
                 Map/insert Text Text (duild.cargoEnv host) "MOOS_HOST_CXX"
                   (C.hostCxx ctx)
             }
     in
        { targets = [cli], cli = cli }
