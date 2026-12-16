-- duild.dhall — project-agnostic duild library.
-- `Map` is the dhallx core extension type (Map : Type -> Type -> Type).
let Env = Map Text Text
let Clang = { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
let Rust = { cargo : Text, rustc : Text, target : Text }
let Toolchains =
      -- A C/C++ toolchain: the driver binaries plus the flags every invocation gets
      -- A Rust toolchain: `target` is the triple for cross builds ("" = host)
      { clang : Optional Clang
      , GCC : Optional Clang
      , Rust : Optional Rust
      , QEMU : Optional { binary : Text, flags : List Text }
      , llvm : Optional { prefix : Text, build : Text }
      , dtc : Optional Text
      }
let Step = { exe : Text, args : List Text, dir : Optional Text }
let step =
      -- dtc binary for dts -> dtb; None = the project default (see ctx)
      -- host LLVM: `prefix` = installed LLVM (clang/lld/llvm-*/clang-tidy/lldb),
      -- `build` = an llvm-project build tree (lit/FileCheck/not live in
      -- <build>/bin). Needed by test harnesses, not by compile steps.
      -- working directory for this step, relative to build/<id>/ (or
      -- absolute); ninja runs everything from build/<id>/, so a step that
      -- needs another cwd renders as `cd <dir> && <argv>`
      λ(exe : Text) ->
        λ(args : List Text) -> ({ exe = exe, args = args, dir = None Text } : Step)
let stepIn =
      λ(dir : Text) ->
        λ(exe : Text) ->
          λ(args : List Text) -> ({ exe = exe, args = args, dir = Some dir } : Step)
let Dep = { name : Text, outputs : List Text }
let Target =
      { name : Text
      , deps : List Dep
      , inputs : List Text
      , implicitInputs : List Text
      , outputs : List Text
      , cmd : List Step
      , onError : <Stop | Continue>
      , env : Env
      , depfile : Optional Text
      , restat : Bool
      , pool : Optional Text
      , description : Optional Text
      , compileFile : Optional Text
      , interactive : Bool
      }
let dep = \t : Target -> ({ name = t.name, outputs = t.outputs } : Dep)
let targetDefaults : Target =
      { name = ""
      , deps = [] : List Dep
      , inputs = [] : List Text
      , implicitInputs = [] : List Text
      , outputs = [] : List Text
      , cmd = [] : List Step
      , onError = <Stop | Continue>.Stop
      , env = Map/empty Text Text
      , depfile = None Text
      , restat = False
      , pool = None Text
      , description = None Text
      , compileFile = None Text
      , interactive = False
      }
let Build = { rootEnv : Env, targets : List Target, default : List Text }
let Variant = { id : Text, toolchains : Toolchains, build : Build }
let joinText =
      λ(xs : List Text) ->
        Optional/fold Text
          (List/fold Text xs (Optional Text)
            (λ(x : Text) ->
              λ(r : Optional Text) ->
                Some (Optional/fold Text r Text (\s : Text -> x ++ " " ++ s) x))
            (None Text)) Text (\s : Text -> s) ""
let Cargo =
      { exe : Text
      , dir : Text
      , targetDir : Text
      , profile : <Debug | Release>
      , features : List Text
      , noDefaultFeatures : Bool
      , triple : Optional Text
      , rustflags : List Text
      , zflags : List Text
      , extraEnv : List { mapKey : Text, mapValue : Text }
      }
let cargoDefaults : Cargo =
      { exe = "cargo"
      , dir = ""
      , targetDir = ""
      , profile = <Debug | Release>.Debug
      , features = [] : List Text
      , noDefaultFeatures = False
      , triple = None Text
      , rustflags = [] : List Text
      , zflags = [] : List Text
      , extraEnv = [] : List { mapKey : Text, mapValue : Text }
      }
let profileDir =
      \p : <Debug | Release> -> merge { Debug = "debug", Release = "release" } p
let cargoArtifact =
      λ(c : Cargo) ->
        λ(rel : Text) ->
          c.targetDir ++ Optional/fold Text c.triple Text (\t : Text -> "/" ++ t) "" ++
            "/" ++ profileDir c.profile ++ "/" ++ rel
let cargoStep =
      λ(c : Cargo) ->
        let release = merge { Debug = False, Release = True } c.profile
        let featureArgs =
              List/fold Text c.features (List Text)
                (λ(f : Text) ->
                  \r : List Text -> List/append Text ["--features", f] r)
                ([] : List Text)
        in
           ({ exe = c.exe
            , args =
              List/append Text ["build"]
                (List/append Text
                  (if release then ["--release"] else [] : List Text)
                  (List/append Text
                    (if c.noDefaultFeatures
                    then ["--no-default-features"]
                    else [] : List Text)
                    (List/append Text featureArgs
                      (List/append Text
                        (Optional/fold Text c.triple (List Text)
                          (\t : Text -> ["--target", t]) ([] : List Text))
                        (List/append Text c.zflags
                          ["--manifest-path", c.dir ++ "/Cargo.toml"])))))
            , dir = None Text
            } : Step)
let cargoEnv =
      λ(c : Cargo) ->
        Map/fromList Text Text
          (List/append { mapKey : Text, mapValue : Text }
            [ { mapKey = "CARGO_TARGET_DIR", mapValue = c.targetDir }
            , { mapKey = "RUSTFLAGS", mapValue = joinText c.rustflags }
            ] c.extraEnv)
let glob = duild/fs/glob
let sources = \dir : Text -> glob (dir ++ "/*.cc")
in
   { Env = Env
   , Clang = Clang
   , Rust = Rust
   , Toolchains = Toolchains
   , Step = Step
   , step = step
   , stepIn = stepIn
   , Dep = Dep
   , dep = dep
   , Target = Target
   , targetDefaults = targetDefaults
   , Build = Build
   , Variant = Variant
   , joinText = joinText
   , Cargo = Cargo
   , cargoDefaults = cargoDefaults
   , cargoArtifact = cargoArtifact
   , cargoStep = cargoStep
   , cargoEnv = cargoEnv
   , glob = glob
   , sources = sources
   }
