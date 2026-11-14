-- toolchains.dhall — generic toolchain definitions + dhall-side converters
-- (toolchains -> Env / flag lists). The Rust renderer never pattern-matches on
-- these; project-specific toolchains (Homebrew LLVM paths, patched QEMU) live
-- in the project's own dhall files.
let duild = ./duild.dhall

let Toolchains = duild.Toolchains

let Env = duild.Env

let toEnv
    : Toolchains → Env
    = λ(tc : Toolchains) →
        let clangEnv =
              λ ( c
                : { cc : Text
                  , cxx : Text
                  , ld : Text
                  , ar : Text
                  , flags : List Text
                  }
                ) →
                Map/fromList
                  Text
                  Text
                  [ { mapKey = "CC", mapValue = c.cc }
                  , { mapKey = "CXX", mapValue = c.cxx }
                  , { mapKey = "LD", mapValue = c.ld }
                  , { mapKey = "AR", mapValue = c.ar }
                  ]

        let rustEnv =
              λ(r : { cargo : Text, rustc : Text, target : Text }) →
                Map/fromList
                  Text
                  Text
                  [ { mapKey = "CARGO", mapValue = r.cargo }
                  , { mapKey = "RUSTC", mapValue = r.rustc }
                  , { mapKey = "RUST_TARGET", mapValue = r.target }
                  ]

        let qemuEnv =
              λ(q : { binary : Text, flags : List Text }) →
                Map/fromList
                  Text
                  Text
                  [ { mapKey = "QEMU", mapValue = q.binary } ]

        in  Map/merge
              Text
              Text
              ( Map/merge
                  Text
                  Text
                  ( Optional/fold
                      { cc : Text
                      , cxx : Text
                      , ld : Text
                      , ar : Text
                      , flags : List Text
                      }
                      tc.clang
                      (Map Text Text)
                      ( λ ( c
                          : { cc : Text
                            , cxx : Text
                            , ld : Text
                            , ar : Text
                            , flags : List Text
                            }
                          ) →
                          clangEnv c
                      )
                      (Map/empty Text Text)
                  )
                  ( Optional/fold
                      { cargo : Text, rustc : Text, target : Text }
                      tc.Rust
                      (Map Text Text)
                      ( λ(r : { cargo : Text, rustc : Text, target : Text }) →
                          rustEnv r
                      )
                      (Map/empty Text Text)
                  )
              )
              ( Optional/fold
                  { binary : Text, flags : List Text }
                  tc.QEMU
                  (Map Text Text)
                  (λ(q : { binary : Text, flags : List Text }) → qemuEnv q)
                  (Map/empty Text Text)
              )

let ccFlags
    : Toolchains → List Text
    = λ(tc : Toolchains) →
        let from =
              λ ( c
                : { cc : Text
                  , cxx : Text
                  , ld : Text
                  , ar : Text
                  , flags : List Text
                  }
                ) →
                c.flags

        let clangFlags =
              Optional/fold
                { cc : Text
                , cxx : Text
                , ld : Text
                , ar : Text
                , flags : List Text
                }
                tc.clang
                (List Text)
                from
                ([] : List Text)

        let gccFlags =
              Optional/fold
                { cc : Text
                , cxx : Text
                , ld : Text
                , ar : Text
                , flags : List Text
                }
                tc.GCC
                (List Text)
                from
                ([] : List Text)

        in  duild.listConcat Text clangFlags gccFlags

let qemuFlags
    : Toolchains → List Text
    = λ(tc : Toolchains) →
        Optional/fold
          { binary : Text, flags : List Text }
          tc.QEMU
          (List Text)
          (λ(q : { binary : Text, flags : List Text }) → q.flags)
          ([] : List Text)

let llvmBin
    : Toolchains → Text
    = λ(tc : Toolchains) →
        Optional/fold
          { prefix : Text, build : Text }
          tc.llvm
          Text
          (λ(l : { prefix : Text, build : Text }) → l.build ++ "/bin")
          ""

let llvmTool
    : Toolchains → Text → Text
    = λ(tc : Toolchains) → λ(name : Text) → llvmBin tc ++ "/" ++ name

let llvmPrefixBin
    : Toolchains → Text
    = λ(tc : Toolchains) →
        Optional/fold
          { prefix : Text, build : Text }
          tc.llvm
          Text
          (λ(l : { prefix : Text, build : Text }) → l.prefix ++ "/bin")
          ""

in  { toEnv, ccFlags, qemuFlags, llvmBin, llvmTool, llvmPrefixBin }
