-- `app` is a real target, but it is not in `build.targets`, so the edge has
-- nothing to point at. The renderer rejects it instead of emitting a ninja
-- edge to a file nothing produces.
-- The lit tests copy this fixture to tests/duild/Output/deps/, so the
-- library import climbs four levels to reach the repo root.
let duild = ../../../../utils/duild/duild.dhall

let app =
      duild.targetDefaults //
        { name = "app"
        , outputs = [ "app" ]
        , cmd = [ duild.step "cc" [ "-o", "app", "../../src/main.cc" ] ]
        }

let all = duild.targetDefaults // { name = "all", deps = [ duild.dep app ] }

in  { id = "deps"
    , toolchains =
        { clang = None { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
        , GCC = None { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
        , Rust = None { cargo : Text, rustc : Text, target : Text }
        , QEMU = None { binary : Text, flags : List Text }
        , llvm = None { prefix : Text, build : Text }
        , dtc = None Text
        }
    , build =
        { rootEnv = Map/empty Text Text
        , targets = [ all ]
        , default = [ "all" ]
        }
    } : duild.Variant
