-- wasm/duild.dhall — the wasm interpreter crate: its cbindgen header and the
-- staticlib the kernel links against.
let C = ../configs/moosk/ctx.dhall

in  λ(ctx : C.Ctx) →
      { targets =
          [ C.cbindgenHeader ctx "wasm" "moos-wasm" "wasm.h"
          , C.rustStaticlib ctx "wasm" "moos_wasm" "wasm-kernel/libmoos_wasm.a"
              [ "wasm/*.rs", "wasm/arch/*.rs" ]
          ]
      }
