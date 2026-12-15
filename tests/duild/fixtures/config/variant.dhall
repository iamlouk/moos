-- `duild config` prints the variant's `config` record as JSON; utils/dhallconf.py
-- reads it instead of paying for a second dhall evaluation. The record is the
-- project's target schema, not part of duild's Variant, so it is opaque here.
--
-- The lit tests copy this directory to tests/duild/Output/config/, so the
-- library import climbs four levels to reach the repo root.
let duild = ../../../../utils/duild/duild.dhall

let config =
      { arch = "test"
      , smp = 2
      , debug = True
      , flags = [ "-O2", "-g" ]
      , uart = { base = 0x10000000, irq = [ 10 ] }
      }

let all = duild.targetDefaults ⫽ { name = "all" }

in  { id = "config"
    , config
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
        , targets = [ all ]
        , default = [ "all" ]
        }
    }
