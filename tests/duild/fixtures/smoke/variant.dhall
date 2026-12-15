-- The lit tests copy this fixture to tests/duild/Output/<test>/smoke/, so the
-- library import climbs five levels to reach the repo root.
let duild = ../../../../../utils/duild/duild.dhall

-- deps are `duild.dep <target>`: a Dep can only be built from a Target value,
-- so a dep cannot name a target that does not exist
let app =
      duild.targetDefaults //
        { name = "app"
        , inputs = [ "src/main.cc" ]
        , outputs = [ "app" ]
        , cmd = [ duild.step "cc" [ "-o", "app", "../../src/main.cc" ] ]
        , env = Map/fromList Text Text [ { mapKey = "WHO", mapValue = "duild" } ]
        , description = Some "link app"
        , compileFile = Some "../../src/main.cc"
        }

let check =
      duild.targetDefaults //
        { name = "check"
        , deps = [ duild.dep app ]
        , outputs = [ "check.stamp" ]
        , cmd =
            [ duild.step "./app" ([] : List Text)
            , duild.step "touch" [ "check.stamp" ]
            ]
        }

let all = duild.targetDefaults // { name = "all", deps = [ duild.dep check ] }

in  { id = "smoke-release"
    , toolchains =
        { clang = None { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
        , GCC = None { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
        , Rust = None { cargo : Text, rustc : Text, target : Text }
        , QEMU = None { binary : Text, flags : List Text }
        , llvm = None { prefix : Text, build : Text }
        , dtc = None Text
        }
    , build =
        { rootEnv = Map/fromList Text Text [ { mapKey = "WHO", mapValue = "duild" } ]
        , targets = [ all, app, check ]
        , default = [ "all" ]
        }
    } : duild.Variant
