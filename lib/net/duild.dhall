-- lib/net/duild.dhall — the Rust net stack crate (moos-net, smoltcp wrapper):
-- cbindgen header netrs.h, and the staticlib the kernel links against. The
-- crate defines no allocator; its panic-handler copy is weakened so the wasm
-- crate's wins at kernel link time (same pattern as lib/fs).
let C = ../../configs/moosk/ctx.dhall
let duild = ../../utils/duild/duild.dhall
in
   λ(ctx : C.Ctx) ->
     let inputs =
           C.append Text (C.globAll ["lib/net/*.rs"])
             ["lib/net/Cargo.toml", "lib/net/Cargo.lock"]
     let weaken =
           [ C.step (C.objcopy ctx)
               [ "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc17rust_begin_unwind"
               , "net-kernel/libmoos_net.a"
               ]
           ]
     let netABase =
           C.cargoTarget (C.kernelCargo ctx "lib/net" "net-kernel")
             "net-kernel/libmoos_net.a" inputs "net-kernel/libmoos_net.a"
             "libmoos_net.a"
     let header = C.cbindgenHeader ctx "lib/net" "moos-net" "netrs.h"
     let staticlib = netABase // { cmd = C.append C.Step netABase.cmd weaken }
     in
        { targets = [header, staticlib]
        , header = header
        , staticlib = staticlib
        }
