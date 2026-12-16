-- configs/moosk/run.dhall — the interactive targets (run, run-interactive,
-- gdb, snake/gol), rendered as console-pool edges ninja re-runs every time;
-- their argv comes from the variant's qemu schema.
let C = ./ctx.dhall
let Target = C.Target
let Dep = C.Dep
let append = C.append
let Boots = { kernel : Target, dtb : Target, user : Target }
in λ(ctx : C.Ctx) ->
     λ(boots : Boots) ->
       let q = ctx.cfg.qemu
       let runTarget =
             λ(name : Text) ->
               λ(deps : List Dep) ->
                 λ(argv : List Text) ->
                   C.defaults //
                     { name = name
                     , deps = deps
                     , interactive = True
                     , cmd =
                       [ C.step "/bin/sh"
                           (C.append Text
                             [ "-c"
                             , "exec \"\${QEMU:-" ++ C.qemuBinary ctx ++
                                 "}\" \"\$@\""
                             , "qemu"
                             ] argv)
                       ]
                     }
       let run =
             runTarget "run" [C.dep boots.kernel]
               (append Text (C.qemuFlags ctx q.smp) q.vserialflags)
       let runInteractive =
             runTarget "run-interactive"
               [C.dep boots.kernel, C.dep boots.dtb, C.dep boots.user]
               (append Text
                 (append Text (C.qemuFlags ctx q.smp) ["-dtb", "moos.dtb"])
                 (append Text (C.shareFlags ctx) q.vserialflags))
       let fbAppTargets =
             -- one fb app auto-run via -append, plus -vnc / -curses variants
             λ(name : Text) ->
               λ(wasm : Text) ->
                 let deps = [C.dep boots.kernel, C.dep boots.dtb, C.dep boots.user]
                 let argv =
                       λ(display : List Text) ->
                         append Text
                           (append Text
                             (append Text (C.dropFlag "-nographic" q.flags)
                               display) ["-smp", "1", "-m", q.mem])
                           (append Text
                             (append Text
                               (C.map Text Text (C.substBuild ctx) q.kernelArgs)
                               [ "-dtb"
                               , "moos.dtb"
                               , "-append"
                               , "run-wasm /bin/" ++ wasm
                               ])
                             (append Text (C.shareFlags ctx)
                               [ "-monitor"
                               , "unix:" ++ name ++ "-mon.sock,server=on,wait=off"
                               ]))
                 in [ runTarget name deps
                        (argv ["-display", "cocoa", "-serial", "stdio"])
                    , runTarget (name ++ "-vnc") deps
                        (argv
                          [ "-display"
                          , "none"
                          , "-vnc"
                          , "127.0.0.1:0"
                          , "-serial"
                          , "stdio"
                          ])
                    , runTarget (name ++ "-curses") deps
                        (argv
                          [ "-display"
                          , "curses"
                          , "-serial"
                          , "file:" ++ name ++ "-serial.log"
                          ])
                    ]
       let gdb =
             runTarget "gdb" [C.dep boots.kernel]
               (append Text (C.qemuFlags ctx q.smp) ["-s", "-S"])
       let fbTargets : List Target =
             if ctx.cfg.drivers.gpu && ctx.cfg.drivers.kbd
             then append Target (fbAppTargets "snake" "snake-wasm.wasm")
                    (fbAppTargets "gol" "gol-wasm.wasm")
             else [] : List Target
       in { targets = append Target [run, runInteractive, gdb] fbTargets }
