-- lib/moosk/duild.dhall — the user-space support library (libmoosk.a).
-- The kernel compiles the same sources separately (obj/shared/*.o, see
-- kernel/duild.dhall): different flags, different consumers.
let C = ../../configs/moosk/ctx.dhall
let Target = C.Target
let Dep = C.Dep
let append = C.append
let map = C.map
in
   λ(ctx : C.Ctx) ->
     let names = ["string", "userio", "alloc", "provider", "printf", "new"]
     -- -MMD/-MP through C.obj: the archive must rebuild when a header the
     -- sources include changes, or a stale .a silently keeps the old stubs.
     let obj =
           λ(n : Text) ->
             let srcRepo = "lib/moosk/" ++ n ++ ".cc"
             in
                C.obj ctx (C.cxx ctx)
                  (C.append Text (C.libFlags ctx) ["-MMD", "-MP"])
                  ([] : List Dep) srcRepo
                  ("lib/" ++ n ++ ".o") (Some (C.src ctx srcRepo))
     let objs = map Text Target obj names
     let archive =
           C.defaults //
             { name = "lib/libmoosk.a"
             , deps = map Target Dep C.dep objs
             , outputs = ["lib/libmoosk.a"]
             , cmd =
               [ C.step (C.ar ctx)
                   (C.append Text ["rcs", "lib/libmoosk.a"]
                     (map Text Text (\n : Text -> "lib/" ++ n ++ ".o") names))
               ]
             }
     in { targets = append Target objs [archive], archive = archive }
