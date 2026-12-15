-- A Dep carries the outputs of the target it was built from. This one was
-- hand-written with the wrong outputs, which is what a dep built from a stale
-- copy of a target looks like: the renderer catches it.
-- The lit tests copy this fixture to tests/duild/Output/deps/, so the
-- library import climbs four levels to reach the repo root.
let duild = ../../../../utils/duild/duild.dhall

let app =
      duild.targetDefaults //
        { name = "app"
        , outputs = [ "app" ]
        , cmd = [ duild.step "cc" [ "-o", "app", "../../src/main.cc" ] ]
        }

let all =
      duild.targetDefaults //
        { name = "all"
        , deps = [ { name = "app", outputs = [ "renamed" ] } ]
        }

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
        , targets = [ all, app ]
        , default = [ "all" ]
        }
    } : duild.Variant
