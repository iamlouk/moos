-- The dhall type is the contract: a field the renderer does not read would be
-- dropped on the floor, so it is an error instead. `rspfile` is not part of
-- duild's Target, so adding it to duild.dhall must not silently do nothing.
-- The list is spelled out instead of `List Target` so the extra field
-- typechecks and reaches the renderer.
let b = ./base.dhall

in  { id = "unknown-field"
    , toolchains = b.toolchains
    , build =
        { rootEnv = Map/empty Text Text
        , targets = [ b.recipe "app" [ "app" ] ⫽ { rspfile = Some "app.rsp" } ]
        , default = [ "app" ]
        }
    }
