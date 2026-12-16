-- wasm/duild.dhall — the wasm interpreter crate: its cbindgen header, the
-- staticlib the kernel links against, and the host CLI tool the test suite
-- drives. Both cargo invocations set CARGO_TARGET_DIR, so nothing is ever
-- written into wasm/.
let C = ../configs/moosk/ctx.dhall
let duild = ../utils/duild/duild.dhall
in
   λ(ctx : C.Ctx) ->
     let inputs = C.crateSrcs "wasm" ["wasm/*.rs", "wasm/arch/*.rs"]
     let header = C.cbindgenHeader ctx "wasm" "moos-wasm" inputs "wasm.h"
     let staticlib =
           C.cargoTarget (C.kernelCargo ctx "wasm" "wasm-kernel")
             "wasm-kernel/libmoos_wasm.a" inputs "wasm-kernel/libmoos_wasm.a"
             "libmoos_wasm.a"
     let host = C.hostCargo ctx "wasm" "../host/wasm"
     let cli =
           C.cargoTarget host (duild.cargoArtifact host "moos-wasm") inputs
             (duild.cargoArtifact host "moos-wasm") "moos-wasm"
     in
        { targets = [header, staticlib, cli]
        , header = header
        , staticlib = staticlib
        , cli = cli
        }
