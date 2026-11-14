-- duild.dhall — project-agnostic duild library.
-- `Map` is the dhallx core extension type (Map : Type -> Type -> Type).
let Env = Map Text Text

let Toolchains =
      { clang :
          Optional
            { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
      , GCC :
          Optional
            { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
      , Rust : Optional { cargo : Text, rustc : Text, target : Text }
      , QEMU : Optional { binary : Text, flags : List Text }
      , -- host LLVM: `prefix` = installed LLVM (clang/lld/llvm-*/clang-tidy/lldb),
        -- `build` = an llvm-project build tree (lit/FileCheck/not live in
        -- <build>/bin). Needed by test harnesses, not by compile steps.
        llvm : Optional { prefix : Text, build : Text }
      }

let Step =
      { exe : Text
      , args : List Text
      , -- working directory for this step, relative to build/<id>/ (or
        -- absolute); ninja runs everything from build/<id>/, so a step that
        -- needs another cwd renders as `cd <dir> && <argv>`
        dir : Optional Text
      }

let step =
      λ(exe : Text) →
      λ(args : List Text) →
        { exe, args, dir = None Text } : Step

let stepIn =
      λ(dir : Text) →
      λ(exe : Text) →
      λ(args : List Text) →
        { exe, args, dir = Some dir } : Step

let Dep = { name : Text, outputs : List Text }

let Target =
      { name : Text
      , deps : List Dep
      , inputs : List Text
      , implicitInputs : List Text
      , outputs : List Text
      , cmd : List Step
      , onError : < Stop | Continue >
      , env : Env
      , depfile : Optional Text
      , restat : Bool
      , pool : Optional Text
      , description : Optional Text
      , compileFile : Optional Text
      , interactive : Bool
      }

let dep = λ(t : Target) → { name = t.name, outputs = t.outputs } : Dep

let targetDefaults
    : Target
    = { name = ""
      , deps = [] : List Dep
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

let Build = { rootEnv : Env, targets : List Target, default : List Text }

let Variant = { id : Text, toolchains : Toolchains, build : Build }

let listConcat
    : ∀(a : Type) → List a → List a → List a
    = λ(a : Type) →
      λ(xs : List a) →
      λ(ys : List a) →
        List/build
          a
          ( λ(list : Type) →
            λ(cons : a → list → list) →
            λ(nil : list) →
              List/fold
                a
                xs
                list
                (λ(x : a) → λ(rest : list) → cons x rest)
                ( List/fold
                    a
                    ys
                    list
                    (λ(y : a) → λ(rest2 : list) → cons y rest2)
                    nil
                )
          )

let joinText =
      λ(xs : List Text) →
        Optional/fold
          Text
          ( List/fold
              Text
              xs
              (Optional Text)
              ( λ(x : Text) →
                λ(r : Optional Text) →
                  Some
                    (Optional/fold Text r Text (λ(s : Text) → x ++ " " ++ s) x)
              )
              (None Text)
          )
          Text
          (λ(s : Text) → s)
          ""

let Cargo =
      { exe : Text
      , dir : Text
      , targetDir : Text
      , profile : < Debug | Release >
      , features : List Text
      , noDefaultFeatures : Bool
      , triple : Optional Text
      , rustflags : List Text
      }

let cargoDefaults
    : Cargo
    = { exe = "cargo"
      , dir = ""
      , targetDir = ""
      , profile = < Debug | Release >.Debug
      , features = [] : List Text
      , noDefaultFeatures = False
      , triple = None Text
      , rustflags = [] : List Text
      }

let profileDir =
      λ(p : < Debug | Release >) →
        merge { Debug = "debug", Release = "release" } p

let cargoArtifact =
      λ(c : Cargo) →
      λ(rel : Text) →
            c.targetDir
        ++  Optional/fold Text c.triple Text (λ(t : Text) → "/" ++ t) ""
        ++  "/"
        ++  profileDir c.profile
        ++  "/"
        ++  rel

let cargoStep =
      λ(c : Cargo) →
        let release = merge { Debug = False, Release = True } c.profile

        let featureArgs =
              List/fold
                Text
                c.features
                (List Text)
                ( λ(f : Text) →
                  λ(r : List Text) →
                    listConcat Text [ "--features", f ] r
                )
                ([] : List Text)

        in    { exe = c.exe
              , args =
                  listConcat
                    Text
                    [ "build" ]
                    ( listConcat
                        Text
                        (if release then [ "--release" ] else [] : List Text)
                        ( listConcat
                            Text
                            ( if    c.noDefaultFeatures
                              then  [ "--no-default-features" ]
                              else  [] : List Text
                            )
                            ( listConcat
                                Text
                                featureArgs
                                ( listConcat
                                    Text
                                    ( Optional/fold
                                        Text
                                        c.triple
                                        (List Text)
                                        (λ(t : Text) → [ "--target", t ])
                                        ([] : List Text)
                                    )
                                    [ "--manifest-path"
                                    , c.dir ++ "/Cargo.toml"
                                    ]
                                )
                            )
                        )
                    )
              , dir = None Text
              }
            : Step

let cargoEnv =
      λ(c : Cargo) →
        Map/fromList
          Text
          Text
          [ { mapKey = "CARGO_TARGET_DIR", mapValue = c.targetDir }
          , { mapKey = "RUSTFLAGS", mapValue = joinText c.rustflags }
          ]

let glob = duild/fs/glob

let sources = λ(dir : Text) → glob (dir ++ "/*.cc")

in  { Env
    , Toolchains
    , Step
    , step
    , stepIn
    , Dep
    , dep
    , Target
    , targetDefaults
    , Build
    , Variant
    , listConcat
    , joinText
    , Cargo
    , cargoDefaults
    , cargoArtifact
    , cargoStep
    , cargoEnv
    , glob
    , sources
    }
