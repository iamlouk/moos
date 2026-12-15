-- user/duild.dhall — guest applications: crt0, one freestanding ELF per
-- user/<app>/<app>.cc, the wasm32 snake module, and the hardlinks into the 9p
-- share (QEMU 9p does not follow symlinks, so the share gets real files).
let C = ../configs/moosk/ctx.dhall
let Target = C.Target
let Dep = C.Dep
let append = C.append
let map = C.map
in
   λ(ctx : C.Ctx) ->
     λ(shared : C.Shared) ->
       let arch = C.arch ctx
       let crt0 =
             C.defaults //
               { name = "user/crt0.o"
               , inputs = ["user/crt0.S"]
               , outputs = ["user/crt0.o"]
               , cmd =
                 [ C.step (C.cc ctx)
                     (C.append Text ctx.cfg.archflags
                       ["-c", C.src ctx "user/crt0.S", "-o", "user/crt0.o"])
                 ]
               }
       let appDirs =
             C.filterOn (C.glob "user/*")
               (λ(e : Text) ->
                 C.exists (e ++ "/" ++ Text/replace "user/" "" e ++ ".cc"))
       let apps =
             C.filterOn
               (map Text Text (\x : Text -> Text/replace "user/" "" x) appDirs)
               (\x : Text -> x != "snake-wasm" && x != "gol-wasm")
       let appElf =
             λ(app : Text) ->
               let src = app ++ "/" ++ app ++ ".cc"
               let outRel = "user/" ++ app ++ ".elf"
               in
                  C.defaults //
                    { name = outRel
                    , deps = [C.dep shared.libmoosk, C.dep crt0]
                    , inputs = ["user/" ++ src, "user/user.ld"]
                    , outputs = [outRel]
                    , cmd =
                      [ C.step (C.cxx ctx)
                          (C.append Text (C.userFlags ctx)
                            [ "-c"
                            , C.src ctx ("user/" ++ src)
                            , "-o"
                            , "user/" ++ app ++ ".o"
                            ])
                      , C.step (C.ld ctx)
                          (C.append Text ctx.cfg.ldarchflags
                            [ "-T" ++ C.src ctx "user/user.ld"
                            , "-o"
                            , outRel
                            , "user/" ++ app ++ ".o"
                            , "user/crt0.o"
                            , "lib/libmoosk.a"
                            ])
                      ]
                    , compileFile = Some (C.src ctx ("user/" ++ src))
                    }
       let appElves =
             map Text { app : Text, elf : Target }
               (\app : Text -> { app = app, elf = appElf app }) apps
       let appLink =
             λ(e : { app : Text, elf : Target }) ->
               let dest = C.src ctx ("tests/fixture/bin/" ++ arch ++ "/" ++ e.app)
               in
                  C.defaults //
                    { name = dest
                    , deps = [C.dep e.elf]
                    , outputs = [dest]
                    , cmd =
                      [ C.step "mkdir"
                          ["-p", C.src ctx ("tests/fixture/bin/" ++ arch)]
                      , C.step "ln" ["-f", "user/" ++ e.app ++ ".elf", dest]
                      ]
                    }
       let snakeWasm =
             C.defaults //
               { name = "snake-wasm.wasm"
               , inputs = ["user/snake-wasm/snake-wasm.cc"]
               , outputs = ["snake-wasm.wasm"]
               , cmd =
                 [ C.step (C.cxx ctx)
                     [ "--target=wasm32-unknown-unknown"
                     , "-O2"
                     , "-g"
                     , "-nostdlib"
                     , "-Wl,--no-entry"
                     , "-Wl,--export=_start"
                     , "-o"
                     , "snake-wasm.wasm"
                     , C.src ctx "user/snake-wasm/snake-wasm.cc"
                     ]
                 ]
               }
       let wasmApp =
             λ(app : Text) ->
               let wasm =
                     C.defaults //
                       { name = app ++ ".wasm"
                       , inputs = ["user/" ++ app ++ "/" ++ app ++ ".cc"]
                       , outputs = [app ++ ".wasm"]
                       , cmd =
                         [ C.step (C.cxx ctx)
                             [ "--target=wasm32-unknown-unknown"
                             , "-O2"
                             , "-g"
                             , "-nostdlib"
                             , "-Wl,--no-entry"
                             , "-Wl,--export=_start"
                             , "-o"
                             , app ++ ".wasm"
                             , C.src ctx ("user/" ++ app ++ "/" ++ app ++ ".cc")
                             ]
                         ]
                       }
               let link =
                     let dest = C.src ctx ("tests/fixture/bin/" ++ app ++ ".wasm")
                     in
                       C.defaults //
                         { name = dest
                         , deps = [C.dep wasm]
                         , outputs = [dest]
                         , cmd =
                           [ C.step "mkdir"
                               ["-p", C.src ctx "tests/fixture/bin"]
                           , C.step "ln" ["-f", app ++ ".wasm", dest]
                           ]
                         }
               in  { wasm = wasm, link = link }
       let snakeWasm = (wasmApp "snake-wasm").wasm
       let snakeWasmLink = (wasmApp "snake-wasm").link
       let golWasm = (wasmApp "gol-wasm").wasm
       let golWasmLink = (wasmApp "gol-wasm").link
       let links = map { app : Text, elf : Target } Target appLink appElves
       let userPhony =
             C.phony "user"
               (append Dep (map Target Dep C.dep links)
                 [ C.dep snakeWasmLink
                 , C.dep golWasmLink
                 , C.dep shared.rustUser
                 ])
       in
          { targets =
            append Target [crt0]
              (append Target (map Text Target appElf apps)
                (append Target links
                  [ snakeWasm
                  , snakeWasmLink
                  , golWasm
                  , golWasmLink
                  , userPhony
                  ]))
          , user = userPhony
          }
