-- lib/moosk/duild.dhall — the user-space support library (libmoosk.a).
-- The kernel compiles the same sources separately (obj/shared/*.o, see
-- kernel/duild.dhall): different flags, different consumers.
let C = ../../configs/moosk/ctx.dhall

let Target = C.Target

let Dep = C.Dep

let append = C.append

let map = C.map

in  λ(ctx : C.Ctx) →
      let names = [ "string", "userio", "alloc", "provider", "printf", "new" ]

      let obj =
            λ(n : Text) →
                C.defaults
              ⫽ { name = "lib/" ++ n ++ ".o"
                , inputs = [ "lib/moosk/" ++ n ++ ".cc" ]
                , outputs = [ "lib/" ++ n ++ ".o" ]
                , cmd =
                  [ C.step
                      (C.cxx ctx)
                      ( C.append
                          Text
                          (C.libFlags ctx)
                          [ "-c"
                          , C.src ctx ("lib/moosk/" ++ n ++ ".cc")
                          , "-o"
                          , "lib/" ++ n ++ ".o"
                          ]
                      )
                  ]
                , compileFile = Some (C.src ctx ("lib/moosk/" ++ n ++ ".cc"))
                }

      let objs = map Text Target obj names

      let archive =
              C.defaults
            ⫽ { name = "lib/libmoosk.a"
              , deps = map Target Dep C.dep objs
              , outputs = [ "lib/libmoosk.a" ]
              , cmd =
                [ C.step
                    (C.ar ctx)
                    ( C.append
                        Text
                        [ "rcs", "lib/libmoosk.a" ]
                        ( map
                            Text
                            Text
                            (λ(n : Text) → "lib/" ++ n ++ ".o")
                            names
                        )
                    )
                ]
              }

      in  { targets = append Target objs [ archive ], archive }
