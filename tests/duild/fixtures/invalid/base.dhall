-- Shared scaffolding for the invalid-graph fixtures: each one is a valid
-- variant except for the single thing it gets wrong.
--
-- The lit tests copy this directory to tests/duild/Output/invalid/, so the
-- library import climbs four levels to reach the repo root.
let duild = ../../../../utils/duild/duild.dhall

let toolchains
    : duild.Toolchains
    = { clang =
          None { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
      , GCC =
          None { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
      , Rust = None { cargo : Text, rustc : Text, target : Text }
      , QEMU = None { binary : Text, flags : List Text }
      , llvm = None { prefix : Text, build : Text }
      , dtc = None Text
      }

in  { duild
    , toolchains
    , variant =
        λ(id : Text) →
        λ(targets : List duild.Target) →
        λ(default : List Text) →
          { id
          , toolchains
          , build = { rootEnv = Map/empty Text Text, targets, default }
          }
    , phony = λ(name : Text) → duild.targetDefaults ⫽ { name }
    , recipe =
        λ(name : Text) →
        λ(outputs : List Text) →
            duild.targetDefaults
          ⫽ { name, outputs, cmd = [ duild.step "true" ([] : List Text) ] }
    }
