-- lib/net/duild.dhall — the Rust net stack crate (smoltcp wrapper): cbindgen
-- header and kernel staticlib, its panic handler weakened like lib/fs.
let C = ../../configs/moosk/ctx.dhall
let duild = ../../utils/duild/duild.dhall
in
   λ(ctx : C.Ctx) ->
     let inputs = C.crateSrcs "lib/net" ["lib/net/*.rs"]
     let weaken =
           [ C.step (C.objcopy ctx)
               [ "--wildcard"
               , "--weaken-symbol=_RNv*___rustc*"
               , "net-kernel/libmoos_net.a"
               ]
           ]
     let netABase =
           C.cargoTarget (C.kernelCargo ctx "lib/net" "net-kernel")
             "net-kernel/libmoos_net.a" inputs "net-kernel/libmoos_net.a"
             "libmoos_net.a"
     let header = C.cbindgenHeader ctx "lib/net" "moos-net" inputs "netrs.h"
     let staticlib = netABase // { cmd = C.append C.Step netABase.cmd weaken }
     in
        { targets = [header, staticlib]
        , header = header
        , staticlib = staticlib
        }
