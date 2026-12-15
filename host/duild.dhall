-- host/duild.dhall — the moos(k) host runner crate: the `moos-host` CLI,
-- a host tool like the wasm/ and lib/fs/ CLIs (variant-independent, shared
-- by every variant's graph, CARGO_TARGET_DIR = build/host/host). The guest
-- engine is a path dependency on wasm/, so its sources are inputs here too.
let C = ../configs/moosk/ctx.dhall
let duild = ../utils/duild/duild.dhall
let Target = C.Target
let Dep = C.Dep
let map = C.map
let append = C.append
in
   λ(ctx : C.Ctx) ->
     let inputs =
           C.append Text
             (C.globAll
               [ "host/*.rs"
               , "host/Cargo.toml"
               , "host/Cargo.lock"
               , "kernel/arch/host/*.cc"
               , "kernel/arch/host/*.hh"
               , "kernel/arch/host/config.def"
               , "wasm/*.rs"
               , "wasm/arch/*.rs"
               , "wasm/Cargo.toml"
               , "wasm/Cargo.lock"
               , "lib/moosk/moosk/moosk.hh"
               , "lib/moosk/moosk/string.hh"
               , "lib/moosk/moosk/syscall.hh"
               , "lib/moosk/moosk/sync.hh"
               , "lib/moosk/moosk/attrs.hh"
               , "lib/moosk/moosk/alloc.hh"
               , "lib/moosk/moosk/printf.hh"
               , "lib/moosk/userlib.hh"
               , "kernel/config.hh"
               , "kernel/hal.hh"
               , "kernel/sched.hh"
               , "kernel/vfs.hh"
               , "kernel/console.hh"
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
               ]) ([] : List Text)
     let host = C.hostCargo ctx "host" "../host/host"
     let cliBase =
           C.cargoTarget host (duild.cargoArtifact host "moos-host") inputs
             (duild.cargoArtifact host "moos-host") "moos-host"
     let cli =
           -- build.rs compiles the kernel/arch/host C++ core with the same
           -- host clang++ the header tests use
           cliBase //
             { env =
               Map/insert Text Text (duild.cargoEnv host) "MOOS_HOST_CXX"
                 (C.hostCxx ctx)
             }
     let guestSrcs =
           -- the host-arch moosk guest ELF (user/tests) the runner executes
           -- in-process: a freestanding ELF for the HOST triple (uname -m picks
           -- aarch64-unknown-elf vs x86_64-unknown-elf — dhall cannot run uname,
           -- so this is one shell edge instead of per-file compile edges), with
           -- the MOOSK_HOST_GUEST syscall trampoline, linked at the hosted user
           -- window base. No MOOSK_HOSTED here: the guest is freestanding, so
           -- moosk.hh spells its own fixed-width types and needs no libc++.
           [ "user/tests/tests.cc"
           , "kernel/arch/host/guest-rt.cc"
           , "lib/moosk/userio.cc"
           , "lib/moosk/provider.cc"
           , "lib/moosk/alloc.cc"
           , "lib/moosk/string.cc"
           , "lib/moosk/printf.cc"
           , "lib/moosk/new.cc"
           ]
     let guestInputs =
           append Text
             [ "kernel/arch/host/guest.ld"
             , "kernel/arch/host/guest-crt0.S"
             , "kernel/arch/host/guest-rt.cc"
             , "lib/moosk/moosk/moosk.hh"
             , "lib/moosk/moosk/string.hh"
             , "lib/moosk/moosk/syscall.hh"
             , "lib/moosk/moosk/sync.hh"
             , "lib/moosk/moosk/attrs.hh"
             , "lib/moosk/moosk/alloc.hh"
             , "lib/moosk/moosk/printf.hh"
             , "lib/moosk/userlib.hh"
             ] guestSrcs
     let guestElf =
           C.defaults //
             { name = "../host/guest/tests.elf"
             , inputs = guestInputs
             , outputs = ["../host/guest/tests.elf"]
             , cmd =
               [ C.sh
                   ("set -e; case \"\$(uname -m)\" in arm64) t=aarch64-unknown-elf; em=aarch64linux;; x86_64) t=x86_64-unknown-elf; em=elf_x86_64;; *) echo \"moos-host guest: unsupported host \$(uname -m)\" >&2; exit 1;; esac; " ++
                     "mkdir -p ../host/guest/obj; " ++ "for s in " ++
                     C.join guestSrcs ++ "; do " ++ C.cxx ctx ++
                     " --target=\$t -std=c++23 -O2 -DMOOSK_HOST_GUEST -ffreestanding -fno-exceptions -fno-rtti -fno-threadsafe-statics -nostdinc++ -Wall -Wextra -Werror -Wno-unused-parameter -I" ++
                     C.src ctx "lib/moosk" ++ " -I" ++ C.src ctx "lib" ++ " -c " ++
                     C.src ctx "\$s" ++
                     " -o ../host/guest/obj/\$(basename \$s).o || exit 1; done; " ++
                     C.cxx ctx ++ " --target=\$t -c " ++
                     C.src ctx "kernel/arch/host/guest-crt0.S" ++
                     " -o ../host/guest/obj/crt0.o; " ++ C.ld ctx ++ " -m \$em -T " ++
                     C.src ctx "kernel/arch/host/guest.ld" ++
                     " -o ../host/guest/tests.elf ../host/guest/obj/*.o")
               ]
             }
     in { targets = [cli, guestElf], cli = cli, guest = guestElf }
