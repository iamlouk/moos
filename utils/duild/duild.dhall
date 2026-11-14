-- duild.dhall — project-agnostic duild library (v3, matches PLAN.md §0).
-- `Map` is the dhallx core extension type (Map : Type -> Type -> Type).

let Env = Map Text Text

let Toolchains =
      { clang : Optional { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
      , GCC   : Optional { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
      , Rust  : Optional { cargo : Text, rustc : Text, target : Text }
      , QEMU  : Optional { binary : Text, flags : List Text }
      , -- host LLVM: `prefix` = installed LLVM (clang/lld/llvm-*/clang-tidy/lldb),
        -- `build` = an llvm-project build tree (lit/FileCheck/not live in
        -- <build>/bin). Needed by test harnesses, not by compile steps.
        llvm  : Optional { prefix : Text, build : Text }
      }

let Step =
      { exe : Text
      , args : List Text
      , -- working directory for this step (repo-root-relative or absolute);
        -- ninja runs everything from build/<id>/, so a step that needs another
        -- cwd renders as `cd <dir> && <argv>`
        dir : Optional Text
      }

-- one argv step, run from build/<id>/
let step = λ(exe : Text) → λ(args : List Text) → { exe = exe, args = args, dir = None Text } : Step

-- one argv step, run from `dir`
let stepIn =
      λ(dir : Text) → λ(exe : Text) → λ(args : List Text) →
        { exe = exe, args = args, dir = Some dir } : Step

let Target =
      { name : Text
      , deps : List Text
      , inputs : List Text
      , implicitInputs : List Text
      , outputs : List Text              -- build/<id>/ relative; [] => phony
      , cmd : List Step
      , onError : < Stop | Continue >
      , env : Env
      , depfile : Optional Text
      , restat : Bool
      , pool : Optional Text
      , description : Optional Text
      , compileFile : Optional Text      -- when set: emit a compile_commands.json entry
      , interactive : Bool               -- run target: no outputs, console pool,
                                         -- always re-runs (snake, run, gdb)
      }

-- Merge over this to get defaults for every optional-ish field:
--   duild.targetDefaults // { name = "...", cmd = [...], outputs = [...] }
let targetDefaults : Target =
      { name = ""                       -- always overridden
      , deps = [] : List Text
      , inputs = [] : List Text
      , implicitInputs = [] : List Text
      , outputs = [] : List Text
      , cmd = [] : List Step
      , onError = < Stop | Continue >.Stop
      , env = Map/empty Text Text
      , depfile = None Text
      , restat = False
      , pool = None Text
      , description = None Text
      , compileFile = None Text
      , interactive = False
      }

let Build =
      { rootEnv : Env
      , targets : List Target
      , default : List Text
      }

let Variant =
      { id : Text
      , toolchains : Toolchains
      , build : Build
      }

-- List append (dhallx `++` is Text-only): via List/build/List/fold fusion
let listConcat : forall (a : Type) -> List a -> List a -> List a =
      λ(a : Type) → λ(xs : List a) → λ(ys : List a) →
        List/build a (λ(list : Type) → λ(cons : a -> list -> list) → λ(nil : list) →
          List/fold a xs list (λ(x : a) → λ(rest : list) → cons x rest)
            (List/fold a ys list (λ(y : a) → λ(rest2 : list) → cons y rest2) nil))

-- Source helpers (opt-in glob, decision 19)
let glob = duild/fs/glob
let sources = λ(dir : Text) → glob (dir ++ "/*.cc")

in  { Env, Toolchains, Step, step, stepIn, Target, targetDefaults, Build, Variant, listConcat, glob, sources }
