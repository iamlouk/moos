-- lib/moosk/duild.dhall — the user-space support library (libmoosk.a).
-- The kernel compiles the same sources separately (obj/shared/*.o, see
-- kernel/duild.dhall): different flags, different consumers.
let C = ../../configs/moosk/ctx.dhall

let Target = C.Target
let append = C.append
let map = C.map
let join = C.join

in  λ(ctx : C.Ctx) →
      let names = [ "string", "userio", "alloc", "provider", "printf", "new" ]

      let obj =
            λ(n : Text) →
              C.defaults //
              { name = "lib/" ++ n ++ ".o"
              , inputs = [ "lib/moosk/" ++ n ++ ".cc" ]
              , outputs = [ "lib/" ++ n ++ ".o" ]
              , cmd =
                  [ C.sh
                      ( "cd " ++ ctx.root ++ "/lib/moosk && " ++ C.cxx ctx ++ " " ++ C.libFlags ctx
                        ++ " -c " ++ n ++ ".cc -o " ++ ctx.b ++ "/lib/" ++ n ++ ".o"
                      )
                  ]
              , compileFile = Some (n ++ ".cc")
              }

      let objs = map Text Target obj names

      let archive =
            C.defaults //
            { name = "lib/libmoosk.a"
            , deps = map Target Text (λ(t : Target) → t.name) objs
            , outputs = [ "lib/libmoosk.a" ]
            , cmd =
                [ C.sh
                    ( "cd " ++ ctx.root ++ "/lib/moosk && " ++ C.ar ctx ++ " rcs " ++ ctx.b ++ "/lib/libmoosk.a"
                      ++ join (map Text Text (λ(n : Text) → ctx.b ++ "/lib/" ++ n ++ ".o") names)
                    )
                ]
            }

      in  { targets = append Target objs [ archive ] }
