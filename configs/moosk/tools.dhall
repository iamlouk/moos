-- configs/moosk/tools.dhall — host-tool targets (inspection, formatting,
-- static analysis, test driver, fixtures); recipes that drive repo-relative
-- tools use `stepIn "../.."`.
let C = ./ctx.dhall
let duild = ../../utils/duild/duild.dhall
let Target = C.Target
let Dep = C.Dep
let append = C.append
let run =
      λ(name : Text) ->
        λ(deps : List Dep) ->
          λ(exe : Text) ->
            λ(args : List Text) ->
              C.defaults //
                { name = name
                , deps = deps
                , interactive = True
                , cmd = [C.step exe args]
                }
let runIn =
      λ(dir : Text) ->
        λ(name : Text) ->
          λ(deps : List Dep) ->
            λ(exe : Text) ->
              λ(args : List Text) ->
                C.defaults //
                  { name = name
                  , deps = deps
                  , interactive = True
                  , cmd = [C.stepIn dir exe args]
                  }
let Boots =
      { all : Dep
      , kernel : Dep
      , user : Dep
      , wasmCli : Dep
      , fsCli : Dep
      , hostCli : Dep
      }
let dhallFmt = "build/dhallx/debug/dhall"
let dhallFiles =
      -- the in-tree dhallx formats the build files (the Makefile builds it first)
      append Text
        (append Text (duild.glob "*.dhall")
          (append Text (duild.glob "configs/*.dhall")
            (append Text (duild.glob "configs/moosk/*.dhall")
              (append Text (duild.glob "configs/variants/*.dhall")
                (duild.glob "configs/ci/*.dhall")))))
        (append Text
          (append Text (duild.glob "kernel/*.dhall")
            (append Text (duild.glob "lib/fs/*.dhall")
              (append Text (duild.glob "lib/moosk/*.dhall")
                (duild.glob "lib/net/*.dhall"))))
          (append Text
            (append Text (duild.glob "user/*.dhall") (duild.glob "wasm/*.dhall"))
            (append Text (duild.glob "host/*.dhall")
              (duild.glob "utils/duild/*.dhall"))))
let fmtDirs = ["kernel", "lib", "user", "utils/clang-tidy-mooskid"]
let fmtCrates =
      -- Rust user apps (user/<app>/Cargo.toml) join the fmt list via glob
      append Text
        [ "dhallx"
        , "wasm"
        , "lib/fs"
        , "lib/net"
        , "lib/moos-rs"
        , "utils/duild"
        , "host"
        ]
        (List/map Text Text (λ(p : Text) -> Text/replace "/Cargo.toml" "" p)
          (duild.glob "user/*/Cargo.toml"))
in λ(ctx : C.Ctx) ->
     λ(boots : Boots) ->
       let kernel = boots.kernel
       let size = run "size" [kernel] (C.llvmPrefixTool ctx "llvm-size") ["moosk"]
       let disasm =
             run "disasm" [kernel] (C.llvmPrefixTool ctx "llvm-objdump")
               ["-d", "--no-show-raw-insn", "moosk"]
       let headers =
             run "headers" [kernel] (C.llvmPrefixTool ctx "llvm-readelf")
               ["-hl", "moosk"]
       let symbols =
             run "symbols" [kernel] (C.llvmPrefixTool ctx "llvm-nm") ["moosk"]
       let lldb =
             run "lldb" [kernel] (C.llvmPrefixTool ctx "lldb")
               ["moosk", "-o", "gdb-remote localhost:1234"]
       let analyze =
             run "analyze" [kernel] "python3"
               [ "../../utils/analyze-run.py"
               , "compile_commands.json"
               , C.llvmPrefixTool ctx "clang"
               ]
       let tidyPlugin =
             C.defaults //
               { name = "../tidy-plugin/mooskid-tidy.so"
               , inputs = ["utils/clang-tidy-mooskid/mooskid-tidy.cc"]
               , outputs = ["../tidy-plugin/mooskid-tidy.so"]
               , cmd =
                 [ C.stepIn "../.." "make"
                     [ "-C"
                     , "utils/clang-tidy-mooskid"
                     , "LLVM_PREFIX=" ++ C.llvmPrefix ctx
                     ]
                 ]
               }
       let tidy =
             run "tidy" [kernel, C.dep tidyPlugin] "python3"
               [ "../../utils/tidy-run.py"
               , "compile_commands.json"
               , C.llvmPrefixTool ctx "clang-tidy"
               , "../tidy-plugin/mooskid-tidy.so"
               ]
       let loc =
             runIn "../.." "loc" ([] : List Dep) "tokei"
               [ "--exclude"
               , "wasm/wasi"
               , "--exclude"
               , "wasm/wasmspec"
               , "--exclude"
               , "tests"
               , "--exclude"
               , "build"
               , "--compact"
               , "--sort"
               , "code"
               ]
       let fmtBin = ctx.cfg.toolchain.clang_format
       let fmtVer = ctx.cfg.toolchain.clang_format_version
       -- the pinned clang-format is a separate install, so probe the usual
       -- places; none reporting the pinned version is a failure, not a skip
       let fmtCandidates =
             [ fmtBin
             , env:HOME as Text ++ "/Library/Python/3.9/bin/clang-format"
             ]
       let pickFmt =
             "CF=''; for c in " ++ C.join fmtCandidates ++
               "; do v=\$(\"\$c\" --version 2>/dev/null) || continue; case \"\$v\" in *\"version " ++
               fmtVer ++
               "\"*) echo \"fmt: using \$c (\$v)\"; CF=\$c; break;; esac; done; " ++
               "[ -n \"\$CF\" ] || { echo \"fmt: " ++ C.join fmtCandidates ++
               " still is not clang-format " ++ fmtVer ++
               " (pinned in configs/base.dhall); pip install clang-format==" ++
               fmtVer ++ "\" >&2; exit 1; }; "
       let fmtCxx =
             λ(check : Bool) ->
               runIn "../.." (if check then "fmt-check-cxx" else "fmt-cxx")
                 ([] : List Dep) "/bin/sh"
                 [ "-c"
                 , pickFmt ++ "find " ++ C.join fmtDirs ++
                     " \\( -name '*.cc' -o -name '*.hh' -o -name '*.h' \\) -print0" ++
                     " | xargs -0 \"\$CF\"" ++
                     (if check then " --dry-run --Werror" else " -i")
                 ]
       let fmtRust =
             λ(check : Bool) ->
               runIn "../.." (if check then "fmt-check-rust" else "fmt-rust")
                 ([] : List Dep) "/bin/sh"
                 [ "-c"
                 -- the pinned rustfmt lives in its own toolchain
                 , "rc=\"rustup run " ++ ctx.cfg.toolchain.rust.fmt_toolchain ++
                     " cargo\"; " ++
                     "v=\$(\$rc fmt --version 2>&1) || { echo \"fmt: \$rc is unavailable" ++
                     " (rustup toolchain " ++ ctx.cfg.toolchain.rust.fmt_toolchain ++
                     ")\" >&2; exit 1; }; case \"\$v\" in *\"rustfmt " ++
                     ctx.cfg.toolchain.rust.fmt_version ++
                     "\"*) echo \"fmt: using \$v\";; *) echo \"fmt: \$v is not the pinned rustfmt " ++
                     ctx.cfg.toolchain.rust.fmt_version ++
                     " (configs/base.dhall)\" >&2; exit 1;; esac; for c in " ++
                     C.join fmtCrates ++ "; do (cd \$c && \$rc fmt" ++
                     (if check then " --check" else "") ++ ") || exit 1; done"
                 ]
       let fmtDhall =
             λ(check : Bool) ->
               runIn "../.." (if check then "fmt-check-dhall" else "fmt-dhall")
                 ([] : List Dep) "/bin/sh"
                 [ "-c"
                 -- the pin is the dhallx commit whose --format output is canonical
                 , "c=\$(git log -1 --format=%h -- dhallx); [ \"\$c\" = \"" ++
                     ctx.cfg.toolchain.dhallx_format ++
                     "\" ] || { echo \"fmt: in-tree dhallx is \$c, pinned " ++
                     ctx.cfg.toolchain.dhallx_format ++
                     " (configs/base.dhall); run fmt-dhall and re-pin\" >&2; exit 1; }; " ++
                     "echo \"fmt: using " ++ dhallFmt ++ " at \$c\"; for f in " ++
                     C.join dhallFiles ++ "; do " ++ dhallFmt ++
                     (if check
                     then " --format --format-check"
                     else " --format --in-place") ++ " \"\$f\" || exit 1; done"
                 ]
       let fmt =
             C.phony "fmt"
               [ C.dep (fmtCxx False)
               , C.dep (fmtRust False)
               , C.dep (fmtDhall False)
               ]
       let fmtCheck =
             C.phony "fmt-check"
               [ C.dep (fmtCxx True)
               , C.dep (fmtRust True)
               , C.dep (fmtDhall True)
               ]
       let litEnv =
             Map/fromList Text Text
               [ { mapKey = "MOOS_WASM_BIN"
                 , mapValue = "build/host/wasm/debug/moos-wasm"
                 }
               , { mapKey = "DHALL_BIN", mapValue = "build/dhallx/debug/dhall" }
               , { mapKey = "FAT32_BIN"
                 , mapValue = "build/host/fs/debug/moos-fs"
                 }
               , { mapKey = "DUILD_BIN"
                 , mapValue = "build/duild/release/duild"
                 }
               , { mapKey = "MOOS_HOST_BIN"
                 , mapValue = "build/host/host/debug/moos-host"
                 }
               , { mapKey = "MOOS_LLVM_BIN", mapValue = C.llvmBuildBin ctx }
               , { mapKey = "MOOS_HOST_CXX", mapValue = C.hostCxx ctx }
               ]
       let testLit =
             C.defaults //
               { name = "test-lit"
               , deps =
                 [ boots.kernel
                 , boots.user
                 , boots.wasmCli
                 , boots.fsCli
                 , boots.hostCli
                 ]
               , interactive = True
               , env = litEnv
               -- deliberately below the host core count: parallel QEMU boots
               -- starve each other and flake (run llvm-lit directly for more)
               , cmd =
                 [ C.stepIn "../.." (C.llvmTool ctx "llvm-lit")
                     ["-v", "-j", "8", "tests/"]
                 ]
               }
       let testCargo =
             C.defaults //
               { name = "test-cargo"
               , interactive = True
               , cmd =
                 [ C.stepIn "../.." "/bin/sh"
                     [ "-c"
                     , "CARGO_TARGET_DIR=build/dhallx " ++ C.cargo ctx ++
                         " test --lib --manifest-path dhallx/Cargo.toml"
                     ]
                 , C.stepIn "../.." "/bin/sh"
                     [ "-c"
                     , "CARGO_TARGET_DIR=build/host/wasm " ++ C.cargo ctx ++
                         " test --lib --manifest-path wasm/Cargo.toml"
                     ]
                 , C.stepIn "../.." "/bin/sh"
                     [ "-c"
                     , "CARGO_TARGET_DIR=build/host/fs " ++ C.cargo ctx ++
                         " test --lib --manifest-path lib/fs/Cargo.toml"
                     ]
                 , C.stepIn "../.." "/bin/sh"
                     [ "-c"
                     , "CARGO_TARGET_DIR=build/host/net " ++ C.cargo ctx ++
                         " test --lib --manifest-path lib/net/Cargo.toml"
                     ]
                 , C.stepIn "../.." "/bin/sh"
                     [ "-c"
                     , "CARGO_TARGET_DIR=build/host/moos-rs " ++ C.cargo ctx ++
                         " test --lib --manifest-path lib/moos-rs/Cargo.toml"
                     ]
                 , C.stepIn "../.." "/bin/sh"
                     [ "-c"
                     , "CARGO_TARGET_DIR=build/duild " ++ C.cargo ctx ++
                         " test --lib --manifest-path utils/duild/Cargo.toml"
                     ]
                 ]
               }
       let test = C.phony "test" [C.dep testLit, C.dep testCargo]
       let fsBin = "../host/fs/debug/moos-fs"
       let fat32Img = "../../tests/fat32/fixtures/basic.img"
       let fat16Img = "../../tests/fat16/fixtures/basic.img"
       let ext2Img = "../../tests/ext2/fixtures/basic.img"
       let iso9660Img = "../../tests/iso9660/fixtures/basic.img"
       let fat32Fixture =
             C.defaults //
               { name = "fs-fixture-fat32"
               , deps = [boots.fsCli]
               , outputs = [fat32Img]
               , cmd =
                 [ C.step "mkdir" ["-p", "../../tests/fat32/fixtures"]
                 , C.step fsBin ["mkfs", fat32Img, "64"]
                 , C.step fsBin
                     ["write", fat32Img, "/HELLO.TXT", "Hello, FAT32!"]
                 , C.step fsBin ["mkdir", fat32Img, "/DOCS"]
                 , C.step fsBin ["write", fat32Img, "/DOCS/A.TXT", "aaaa"]
                 ]
               }
       let fat16Fixture =
             C.defaults //
               { name = "fs-fixture-fat16"
               , deps = [boots.fsCli]
               , outputs = [fat16Img]
               , cmd =
                 [ C.step "mkdir" ["-p", "../../tests/fat16/fixtures"]
                 , C.step fsBin ["mkfs-fat16", fat16Img, "32"]
                 , C.step fsBin
                     ["write", fat16Img, "/HELLO.TXT", "Hello, FAT16!"]
                 , C.step fsBin ["mkdir", fat16Img, "/DOCS"]
                 , C.step fsBin ["write", fat16Img, "/DOCS/A.TXT", "aaaa"]
                 ]
               }
       let ext2Fixture =
             C.defaults //
               { name = "fs-fixture-ext2"
               , deps = [boots.fsCli]
               , outputs = [ext2Img]
               , cmd =
                 [ C.step "mkdir" ["-p", "../../tests/ext2/fixtures"]
                 , C.step fsBin ["mkfs-ext2", ext2Img]
                 , C.step fsBin ["write", ext2Img, "/hello.txt", "Hello, ext2!"]
                 , C.step fsBin ["mkdir", ext2Img, "/docs"]
                 , C.step fsBin ["write", ext2Img, "/docs/a.txt", "aaaa"]
                 ]
               }
       let iso9660Fixture =
             C.defaults //
               { name = "fs-fixture-iso9660"
               , deps = [boots.fsCli]
               , implicitInputs =
                 C.globAll
                   ["tests/iso9660/fixture/*", "tests/iso9660/fixture/docs/*"]
               , outputs = [iso9660Img]
               , cmd =
                 [ C.step "mkdir" ["-p", "../../tests/iso9660/fixtures"]
                 , C.step fsBin
                     [ "mkfs-iso9660"
                     , iso9660Img
                     , "../../tests/iso9660/fixture"
                     , "1"
                     ]
                 ]
               }
       let fsFixtures =
             C.phony "fs-fixtures"
               [ C.dep fat32Fixture
               , C.dep fat16Fixture
               , C.dep ext2Fixture
               , C.dep iso9660Fixture
               ]
       let checkDhall =
             runIn "../.." "check-dhall" ([] : List Dep) "/bin/sh"
               [ "-c"
               , "for v in configs/variants/*.dhall; do " ++ C.duildBin ++
                   " --root . render \"\$v\" > /dev/null || exit 1; done"
               ]
       let checkLit =
             -- the quick subset: everything except the QEMU boot suites
             C.defaults //
               { name = "check-lit"
               , deps = [boots.wasmCli, boots.fsCli, boots.hostCli]
               , interactive = True
               , env =
                 Map/fromList Text Text
                   (C.append { mapKey : Text, mapValue : Text }
                     (Map/toList Text Text litEnv)
                     [{ mapKey = "MOOS_LIT_EXCLUDE", mapValue = "kernel" }])
               , cmd =
                 [C.stepIn "../.." (C.llvmTool ctx "llvm-lit") ["-v", "tests/"]]
               }
       let check =
             C.phony "check"
               [ boots.all
               , boots.wasmCli
               , boots.fsCli
               , boots.hostCli
               , C.dep checkDhall
               , C.dep checkLit
               ]
       in { targets =
            append Target
              [ size
              , disasm
              , headers
              , symbols
              , lldb
              , analyze
              , tidyPlugin
              , tidy
              , loc
              , fmtCxx False
              , fmtRust False
              , fmtDhall False
              , fmtCxx True
              , fmtRust True
              , fmtDhall True
              , fmt
              , fmtCheck
              , testLit
              , testCargo
              , test
              , fat32Fixture
              , fat16Fixture
              , ext2Fixture
              , iso9660Fixture
              , fsFixtures
              , checkDhall
              , checkLit
              , check
              ] ([] : List Target)
          }
