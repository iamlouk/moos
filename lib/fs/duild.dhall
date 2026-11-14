-- lib/fs/duild.dhall — the Rust filesystem crate: cbindgen header plus the
-- staticlib, with fs's allocator/panic shims weakened so wasm's win at link
-- time (both crates are nostd and define the same lang items).
let C = ../../configs/moosk/ctx.dhall

let Step = C.Step
let append = C.append

in  λ(ctx : C.Ctx) →
      let weaken =
            [ { exe = C.objcopy ctx
              , args =
                  [ "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc12___rust_alloc"
                  , "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc14___rust_dealloc"
                  , "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc14___rust_realloc"
                  , "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc19___rust_alloc_zeroed"
                  , "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc26___rust_alloc_error_handler"
                  , "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc17rust_begin_unwind"
                  , ctx.b ++ "/fs-kernel/libmoos_fs.a"
                  ]
              } : Step
            ]

      let fsABase =
            C.rustStaticlib ctx "lib/fs" "moos_fs" "fs-kernel/libmoos_fs.a"
              [ "lib/fs/*.rs", "lib/fs/fat32/*.rs" ]

      in  { targets =
              [ C.cbindgenHeader ctx "lib/fs" "moos-fs" "fs.h"
              , fsABase // { cmd = append Step fsABase.cmd weaken }
              ]
          }
