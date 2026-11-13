-- duild.dhall — DRAFT v2 project-agnostic duild library. Matches PLAN.md §0.
-- `duild/Map` is the opaque extension type from dhallx/extensions.rs
-- (Map : Type -> Type -> Type; Text/Natural keys only, panics else).

let Map = duild/Map

let Env = Map Text Text

let Toolchains =
      { clang : Optional { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
      , GCC   : Optional { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
      , Rust  : Optional { cargo : Text, rustc : Text, target : Text }
      , QEMU  : Optional { binary : Text, flags : List Text }
      }

let Variant =
      { id : Text                       -- build/<id>/ ; new dims-based ids (rv64-release)
      , config : ./config-schema.dhall  -- placeholder: existing config fields
      , toolchains : Toolchains
      , build : Build
      }

let Step =
      { exe : Text
      , args : List Text
      }

let Target =
      { name : Text
      , deps : List Text                 -- same variant scope
      , inputs : List Text               -- repo-root-relative, on the command line
      , implicitInputs : List Text       -- rebuild-only (linker.ld, generated headers)
      , outputs : List Text              -- build/<id>/ relative; [] => phony
      , cmd : List Step                  -- shell-joined by renderer: && for Stop, ; for Continue
      , onError : < Stop | Continue >   -- default Stop (via mkTarget defaults)
      , env : Env                        -- merged over inherited env, child wins
      , depfile : Optional Text          -- -MMD/-MF depfile consumed by ninja
      , restat : Bool
      , pool : Optional Text             -- e.g. console pool for interactive
      , description : Optional Text      -- ninja description= line
      }

let Build =
      { rootEnv : Env
      , targets : List Target
      , default : List Text              -- conventionally [ "all" ]
      }

in  { Map, Env, Toolchains, Variant, Step, Target, Build }
