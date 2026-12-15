-- The point of typed deps: `duild.dep` takes a Target, so a misspelled name is
-- a type error at evaluation time, not a dangling edge at build time.
-- The lit tests copy this fixture to tests/duild/Output/deps/, so the
-- library import climbs four levels to reach the repo root.
let duild = ../../../../utils/duild/duild.dhall

let all = duild.targetDefaults // { name = "all", deps = [ duild.dep "app" ] }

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
