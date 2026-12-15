-- Paths that ninja's lexer would otherwise split: a space separates words and
-- `:` ends the output list, so both have to be escaped in the manifest. The
-- description carries a `$`, which ninja would expand.
--
-- The lit tests copy this directory to tests/duild/Output/escape/, so the
-- library import climbs four levels to reach the repo root.
let duild = ../../../../utils/duild/duild.dhall

let copy =
      duild.targetDefaults
    ⫽ { name = "copy"
      , inputs = [ "src/in.txt" ]
      , outputs = [ "out dir/a:b.txt" ]
      , cmd = [ duild.step "cp" [ "../../src/in.txt", "out dir/a:b.txt" ] ]
      , description = Some "copy $in"
      , restat = True
      , pool = Some "console"
      }

let run =
      duild.targetDefaults
    ⫽ { name = "run"
      , deps = [ duild.dep copy ]
      , interactive = True
      , cmd = [ duild.step "true" ([] : List Text) ]
      }

let all = duild.targetDefaults ⫽ { name = "all", deps = [ duild.dep copy ] }

in  { id = "escape"
    , toolchains =
        { clang =
            None { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
        , GCC =
            None { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
        , Rust = None { cargo : Text, rustc : Text, target : Text }
        , QEMU = None { binary : Text, flags : List Text }
        , llvm = None { prefix : Text, build : Text }
        , dtc = None Text
        }
    , build =
        { rootEnv = Map/empty Text Text
        , targets = [ all, copy, run ]
        , default = [ "all" ]
        }
    }
