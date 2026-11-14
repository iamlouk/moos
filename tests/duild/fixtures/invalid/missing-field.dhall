-- A target missing a field: the error has to say which of the hundreds of
-- targets it is. The list is spelled out instead of `List Target` so the
-- record can be incomplete.
let b = ./base.dhall

let duild = b.duild

in  { id = "missing-field"
    , toolchains = b.toolchains
    , build =
        { rootEnv = Map/empty Text Text
        , targets =
          [ { name = "obj/foo.o"
            , outputs = [ "foo.o" ]
            , cmd = [ duild.step "true" ([] : List Text) ]
            }
          ]
        , default = [ "obj/foo.o" ]
        }
    }
