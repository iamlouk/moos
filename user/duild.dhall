-- user/duild.dhall — guest applications: crt0, one freestanding ELF per
-- user/<app>/<app>.cc, the wasm32 snake module, and the hardlinks into the 9p
-- share (QEMU 9p does not follow symlinks, so the share gets real files).
let C = ../configs/moosk/ctx.dhall

let Target = C.Target
let append = C.append
let map = C.map

in  λ(ctx : C.Ctx) →
      let arch = C.arch ctx

      let crt0 =
            C.defaults //
            { name = "user/crt0.o"
            , inputs = [ "user/crt0.S" ]
            , outputs = [ "user/crt0.o" ]
            , cmd =
                [ C.stepIn (ctx.root ++ "/user") (C.cc ctx)
                    (C.append Text ctx.cfg.archflags
                      [ "-c", "crt0.S", "-o", ctx.b ++ "/user/crt0.o" ])
                ]
            }

      -- one subdir per program; snake-wasm/ is not an ELF app (see below)
      let appDirs =
            C.filterOn (C.glob "user/*") (λ(e : Text) → C.exists (e ++ "/" ++ Text/replace "user/" "" e ++ ".cc"))
      let apps =
            C.filterOn (map Text Text (λ(x : Text) → Text/replace "user/" "" x) appDirs) (λ(x : Text) → x != "snake-wasm")

      let appElf =
            λ(app : Text) →
              let src = app ++ "/" ++ app ++ ".cc"
              let outRel = "user/" ++ app ++ ".elf"
              in  C.defaults //
                  { name = outRel
                  , deps = [ "lib/libmoosk.a", "user/crt0.o" ]
                  , inputs = [ "user/" ++ src, "user/user.ld" ]
                  , outputs = [ outRel ]
                  , cmd =
                      [ C.stepIn (ctx.root ++ "/user") (C.cxx ctx)
                          (C.append Text (C.userFlags ctx)
                            [ "-c", src, "-o", ctx.b ++ "/user/" ++ app ++ ".o" ])
                      , C.stepIn (ctx.root ++ "/user") (C.ld ctx)
                          (C.append Text ctx.cfg.ldarchflags
                            [ "-Tuser.ld", "-o", ctx.b ++ "/" ++ outRel
                            , ctx.b ++ "/user/" ++ app ++ ".o"
                            , ctx.b ++ "/user/crt0.o"
                            , ctx.b ++ "/lib/libmoosk.a"
                            ])
                      ]
                  , compileFile = Some src
                  }

      let appLinkName = λ(app : Text) → "../../tests/fixture/bin/" ++ arch ++ "/" ++ app
      let appLink =
            λ(app : Text) →
              let dest = appLinkName app
              in  C.defaults //
                  { name = dest
                  , deps = [ "user/" ++ app ++ ".elf" ]
                  , outputs = [ dest ]
                  , cmd =
                      [ C.step "mkdir" [ "-p", ctx.root ++ "/tests/fixture/bin/" ++ arch ]
                      , C.step "ln"
                          [ "-f", ctx.b ++ "/user/" ++ app ++ ".elf"
                          , ctx.root ++ "/tests/fixture/bin/" ++ arch ++ "/" ++ app
                          ]
                      ]
                  }

      -- freestanding wasm32 module (clang wasm backend, no crt/libc), served by
      -- the 9p share at /bin/snake-wasm.wasm and run via `run-wasm`
      let snakeWasm =
            C.defaults //
            { name = "snake-wasm.wasm"
            , inputs = [ "user/snake-wasm/snake-wasm.cc" ]
            , outputs = [ "snake-wasm.wasm" ]
            , cmd =
                [ C.stepIn (ctx.root ++ "/user") (C.cxx ctx)
                    [ "--target=wasm32-unknown-unknown", "-O2", "-g", "-nostdlib"
                    , "-Wl,--no-entry", "-Wl,--export=_start"
                    , "-o", ctx.b ++ "/snake-wasm.wasm", "snake-wasm/snake-wasm.cc"
                    ]
                ]
            }
      let snakeWasmLink =
            let dest = "../../tests/fixture/bin/snake-wasm.wasm"
            in  C.defaults //
                { name = dest
                , deps = [ "snake-wasm.wasm" ]
                , outputs = [ dest ]
                , cmd =
                    [ C.step "mkdir" [ "-p", ctx.root ++ "/tests/fixture/bin" ]
                    , C.step "ln"
                        [ "-f", ctx.b ++ "/snake-wasm.wasm"
                        , ctx.root ++ "/tests/fixture/bin/snake-wasm.wasm"
                        ]
                    ]
                }

      let userPhony =
            C.phony "user" (append Text (map Text Text appLinkName apps) [ snakeWasmLink.name ])

      in  { targets =
              append Target [ crt0 ]
            (append Target (map Text Target appElf apps)
            (append Target (map Text Target appLink apps)
                    [ snakeWasm, snakeWasmLink, userPhony ]))
          }
