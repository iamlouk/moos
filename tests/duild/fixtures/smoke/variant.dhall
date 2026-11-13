let duild = @DUILD_LIB@
in  { id = "smoke-release"
    , toolchains =
        { clang = None { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
        , GCC = None { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
        , Rust = None { cargo : Text, rustc : Text, target : Text }
        , QEMU = None { binary : Text, flags : List Text }
        , llvm = None { prefix : Text, build : Text }
        }
    , build =
        { rootEnv = Map/fromList Text Text [ { mapKey = "WHO", mapValue = "duild" } ]
        , targets =
            [ duild.targetDefaults // { name = "all", deps = [ "check" ] }
            , duild.targetDefaults //
                { name = "app"
                , inputs = [ "src/main.cc" ]
                , outputs = [ "app" ]
                , cmd = [ { exe = "cc", args = [ "-o", "app", "../../src/main.cc" ] } ]
                , env = Map/fromList Text Text [ { mapKey = "WHO", mapValue = "duild" } ]
                , description = Some "link app"
                , compileFile = Some "src/main.cc"
                }
            , duild.targetDefaults //
                { name = "check"
                , deps = [ "app" ]
                , outputs = [ "check.stamp" ]
                , cmd =
                    [ { exe = "./app", args = [] : List Text }
                    , { exe = "touch", args = [ "check.stamp" ] }
                    ]
                }
            ]
        , default = [ "all" ]
        }
    } : duild.Variant
