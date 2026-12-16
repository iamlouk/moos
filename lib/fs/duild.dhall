-- lib/fs/duild.dhall — the Rust filesystem crate: cbindgen header, the
-- staticlib the kernel links against (with fs's allocator/panic shims weakened
-- so wasm's win at link time — both crates are nostd and define the same lang
-- items), and the host CLI tool the fat32/ext2 test suites drive.
let C = ../../configs/moosk/ctx.dhall
let duild = ../../utils/duild/duild.dhall
in
   λ(ctx : C.Ctx) ->
     let inputs =
           C.append Text (C.globAll ["lib/fs/*.rs", "lib/fs/fat32/*.rs"])
             ["lib/fs/Cargo.toml", "lib/fs/Cargo.lock"]
     let weaken =
           -- weaken ALL __rustc::* lang-item shims (wildcard, independent of the
           -- core disambiguator hash — precompiled std vs -Zbuild-std differ)
           [ C.step (C.objcopy ctx)
               [ "--wildcard"
               , "--weaken-symbol=_RNv*___rustc*"
               , "fs-kernel/libmoos_fs.a"
               ]
           ]
     let fsABase =
           C.cargoTarget (C.kernelCargo ctx "lib/fs" "fs-kernel")
             "fs-kernel/libmoos_fs.a" inputs "fs-kernel/libmoos_fs.a"
             "libmoos_fs.a"
     let header = C.cbindgenHeader ctx "lib/fs" "moos-fs" "fs.h"
     let staticlib = fsABase // { cmd = C.append C.Step fsABase.cmd weaken }
     let host = C.hostCargo ctx "lib/fs" "../host/fs"
     let cli =
           C.cargoTarget host (duild.cargoArtifact host "moos-fs") inputs
             (duild.cargoArtifact host "moos-fs") "moos-fs"
     in
        { targets = [header, staticlib, cli]
        , header = header
        , staticlib = staticlib
        , cli = cli
        }
