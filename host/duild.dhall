-- host/duild.dhall — the moos(k) host runner crate: the `moos-host` CLI, a
-- host tool like the wasm/ and lib/fs/ CLIs (variant-independent, shared by
-- every variant's graph, CARGO_TARGET_DIR = build/host/host). The CLI
-- boot-loads the arm64 bare-metal moosk kernel in-process; the machine
-- emulation (pthread per hart, signal traps, device models) lives in
-- kernel/arch/host/host-*.cc and is compiled by the bmLib edge below into a
-- static archive the cargo binary links via RUSTFLAGS.
let C = ../configs/moosk/ctx.dhall
let duild = ../utils/duild/duild.dhall
let append = C.append
let join = C.join
in
   λ(ctx : C.Ctx) ->
     let bmSrcs =
           [ "kernel/arch/host/host-harts.cc"
           , "kernel/arch/host/host-trap.cc"
           , "kernel/arch/host/host-devices.cc"
           , "kernel/arch/host/host-virtio.cc"
           , "kernel/arch/host/host-trapframe.cc"
           ]
     let bmHeaders =
           [ "kernel/arch/host/host-bm.hh"
           , "kernel/arch/host/host-harts.hh"
           , "kernel/arch/host/host-trapframe.hh"
           , "kernel/arch/host/hostfs-proto.hh"
           , "lib/moosk/moosk/moosk.hh"
           ]
     let bmLib =
           C.defaults //
             { name = "../../build/host/bm/libmoos_host_bm.a"
             , inputs = append Text bmSrcs bmHeaders
             , outputs = ["../../build/host/bm/libmoos_host_bm.a"]
             , cmd =
               [ C.sh
                   ("mkdir -p ../../build/host/bm/obj; for s in " ++ join bmSrcs ++
                     "; do " ++ C.hostCxx ctx ++
                     -- -ffixed-x18: keep x18 out of host-compiled code
                     -- (Darwin reserves it by default; explicit so a future
                     -- non-Darwin arm64 host cannot use it either)
                     " -std=c++23 -O2 -g -DMOOSK_NATIVE -fno-exceptions -fno-rtti -ffixed-x18 -Wall -Wextra -Werror -Wno-unused-parameter -I" ++
                     C.src ctx "kernel/arch/host" ++ " -I" ++ C.src ctx "lib/moosk" ++
                     " -c " ++ C.src ctx "\$s" ++
                     " -o ../../build/host/bm/obj/\$(basename \$s).o || exit 1; done; " ++
                     "ar rcs ../../build/host/bm/libmoos_host_bm.a ../../build/host/bm/obj/*.o")
               ]
             }
     let inputs =
           C.append Text
             (C.globAll
               [ "host/*.rs"
               , "host/Cargo.toml"
               , "host/Cargo.lock"
               , "host/build.rs"
               ]) (append Text bmSrcs bmHeaders)
     let host =
           -- extraEnv feeds build.rs from duild-generated config: the bmLib
           -- archive path (relative to the manifest dir, same as the
           -- fallback build.rs uses for standalone cargo runs)
           C.hostCargo ctx "host" "../host/host" //
             { extraEnv =
               [ { mapKey = "MOOS_HOST_BM_LIB"
                 , mapValue = "../build/host/bm/libmoos_host_bm.a"
                 }
               ]
             }
     let cliBase =
           C.cargoTarget host (duild.cargoArtifact host "moos-host") inputs
             (duild.cargoArtifact host "moos-host") "moos-host"
     let cli = cliBase // { deps = [C.dep bmLib], inputs = cliBase.inputs }
     in { targets = [bmLib, cli], cli = cli }
-- build.rs links the machine-emulation archive (bmLib)
