-- The point of typed deps: `duild.dep` takes a Target, so a misspelled name is
-- a type error at evaluation time, not a dangling edge at build time.
let duild = @DUILD_LIB@

let all = duild.targetDefaults // { name = "all", deps = [ duild.dep "app" ] }

in  { id = "deps"
    , toolchains =
        { clang = None { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
        , GCC = None { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
        , Rust = None { cargo : Text, rustc : Text, target : Text }
        , QEMU = None { binary : Text, flags : List Text }
        , llvm = None { prefix : Text, build : Text }
        }
    , build =
        { rootEnv = Map/empty Text Text
        , targets = [ all ]
        , default = [ "all" ]
        }
    } : duild.Variant
