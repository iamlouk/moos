-- configs/moosk/tools.dhall — host-tool targets: inspection, formatting,
-- static analysis and the test driver. They are duild targets like any other,
-- so the root Makefile only bootstraps dhallx + duild and forwards everything
-- else here (`make size` == `duild build <variant> size`).
--
-- Recipes run with cwd = build/<id>/ like every other target; the ones that
-- drive repo-relative tools use `stepIn "../.."` so their paths read the same
-- as the shell commands they replace.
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
      -- The in-tree dhallx binary formats the build dhall files (the root Makefile
      -- builds it before forwarding any target, so it is always fresh here)
      append Text
        (append Text (duild.glob "*.dhall")
          (append Text (duild.glob "configs/*.dhall")
            (append Text (duild.glob "configs/moosk/*.dhall")
              (append Text (duild.glob "configs/variants/*.dhall")
                (duild.glob "configs/ci/*.dhall")))))
        (append Text
          (append Text (duild.glob "kernel/*.dhall")
            (append Text (duild.glob "lib/fs/*.dhall")
              (duild.glob "lib/moosk/*.dhall")))
          (append Text
            (append Text (duild.glob "user/*.dhall") (duild.glob "wasm/*.dhall"))
            (append Text (duild.glob "host/*.dhall")
              (duild.glob "utils/duild/*.dhall"))))
let fmtDirs = ["kernel", "lib", "user", "utils/clang-tidy-mooskid"]
let fmtCrates =
      -- Rust user apps (user/<app>/Cargo.toml) join the fmt list via glob.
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
       let fmtCxx =
             λ(check : Bool) ->
               runIn "../.." (if check then "fmt-check-cxx" else "fmt-cxx")
                 ([] : List Dep) "/bin/sh"
                 [ "-c"
                 -- pin (user decision 2026-12-15): run only when the resolved
                 -- binary is exactly the pinned clang-format version, else
                 -- print a clear message and skip, so a Homebrew bump cannot
                 -- silently change what "formatted" means
                 , "\"" ++ fmtBin ++ "\" --version 2>/dev/null | grep -q \"version " ++
                     fmtVer ++ "\"" ++ " || { echo \"fmt: " ++ fmtBin ++
                     " is not the pinned clang-format " ++ fmtVer ++
                     " (configs/base.dhall), skipping\"; exit 0; };" ++ "find " ++
                     C.join fmtDirs ++
                     " \\( -name '*.cc' -o -name '*.hh' -o -name '*.h' \\) -print0" ++
                     " | xargs -0 \"" ++ fmtBin ++ "\"" ++
                     (if check then " --dry-run --Werror" else " -i")
                 ]
       let fmtRust =
             λ(check : Bool) ->
               runIn "../.." (if check then "fmt-check-rust" else "fmt-rust")
                 ([] : List Dep) "/bin/sh"
                 [ "-c"
                 -- same pin rule as fmtCxx: run only when the active rustfmt
                 -- is exactly the pinned version, else skip with a message
                 , C.cargo ctx ++ " fmt --version 2>/dev/null | grep -q \"rustfmt " ++
                     ctx.cfg.toolchain.rust.fmt_version ++ "\"" ++
                     " || { echo \"fmt: cargo fmt is not the pinned rustfmt " ++
                     ctx.cfg.toolchain.rust.fmt_version ++
                     " (configs/base.dhall), skipping\"; exit 0; };" ++ "for c in " ++
                     C.join fmtCrates ++ "; do (cd \$c && " ++ C.cargo ctx ++ " fmt" ++
                     (if check then " --check" else "") ++ ") || exit 1; done"
                 ]
       let fmtDhall =
             λ(check : Bool) ->
               runIn "../.." (if check then "fmt-check-dhall" else "fmt-dhall")
                 ([] : List Dep) "/bin/sh"
                 [ "-c"
                 -- same pin rule: run only while the in-tree dhallx is the
                 -- pinned commit whose --format output is canonical
                 , "git log -1 --format=%h -- dhallx | grep -qx \"" ++
                     ctx.cfg.toolchain.dhallx_format ++ "\"" ++
                     " || { echo \"fmt: dhallx moved past pinned " ++
                     ctx.cfg.toolchain.dhallx_format ++
                     " (configs/base.dhall), skipping\"; exit 0; };" ++ "for f in " ++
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
               -- moderate default parallelism: lit defaults to one worker
               -- per host core, and that many parallel QEMU boots starve
               -- each other on a loaded host (input loss, slow boots =
               -- flakes). 8 is a deliberate cap below the 10-core host;
               -- run llvm-lit directly with a higher -j for a faster but
               -- load-sensitive pass.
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
                   [ "tests/iso9660/fixture/*", "tests/iso9660/fixture/docs/*" ]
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
             C.defaults //
               { name = "check-lit"
               , deps = [boots.wasmCli, boots.fsCli, boots.hostCli]
               , interactive = True
               , env = litEnv
               , cmd =
                 [ C.stepIn "../.." (C.llvmTool ctx "llvm-lit")
                     [ "-v"
                     , "tests/duild"
                     , "tests/dhallx"
                     , "tests/wasm"
                     , "tests/fat32"
                     , "tests/fat16"
                     , "tests/ext2"
                     , "tests/iso9660"
                     , "tests/moosk"
                     , "tests/host"
                     ]
                 ]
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
