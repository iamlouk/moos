-- lib/fs/duild.dhall — the Rust filesystem crate: cbindgen header, kernel
-- staticlib (its lang items weakened so wasm's win at link time) and host CLI.
let C = ../../configs/moosk/ctx.dhall
let duild = ../../utils/duild/duild.dhall
in
   λ(ctx : C.Ctx) ->
     let inputs = C.crateSrcs "lib/fs" ["lib/fs/*.rs", "lib/fs/fat32/*.rs"]
     let weaken =
           -- wildcard so the core disambiguator hash does not matter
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
     let header = C.cbindgenHeader ctx "lib/fs" "moos-fs" inputs "fs.h"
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
