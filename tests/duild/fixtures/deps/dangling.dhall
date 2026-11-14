-- `app` is a real target, but it is not in `build.targets`, so the edge has
-- nothing to point at. The renderer rejects it instead of emitting a ninja
-- edge to a file nothing produces.
let duild = @DUILD_LIB@

let app =
      duild.targetDefaults //
        { name = "app"
        , outputs = [ "app" ]
        , cmd = [ duild.step "cc" [ "-o", "app", "../../src/main.cc" ] ]
        }

let all = duild.targetDefaults // { name = "all", deps = [ duild.dep app ] }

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
