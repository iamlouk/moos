-- rv64-qemu.dhall — RISC-V QEMU virt variant: schema config (shared with the
-- legacy configs/targets path and the test runners) + toolchains + the duild
-- build graph. Variant id = build dir name (build/rv64-qemu/).
let duild = ../../utils/duild/duild.dhall
let moosk = ../moosk.dhall
let Schema = ../schema.dhall

let cfg : Schema = ../targets/rv64-qemu.dhall

let root = env:DUILD_ROOT as Text

-- host LLVM: Homebrew install (clang/lld/llvm-*) + the llvm-project build
-- tree (lit/FileCheck/not). Host properties, overridable per machine.
let llvmPrefix = "/opt/homebrew/opt/llvm"
let llvmBuild = env:HOME as Text ++ "/dev/llvm-project/build/rel+deb"

let toolchains : duild.Toolchains =
      { clang = Some
          { cc = llvmPrefix ++ "/bin/clang"
          , cxx = llvmPrefix ++ "/bin/clang"
          , ld = "/opt/homebrew/opt/lld/bin/ld.lld"
          , ar = llvmPrefix ++ "/bin/llvm-ar"
          , flags = [] : List Text
          }
      , GCC = None { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
      , Rust = Some
          { cargo = cfg.toolchain.rust.cargo
          , rustc = cfg.toolchain.rust.rustc
          , target = cfg.toolchain.rust.target
          }
      , QEMU = Some { binary = cfg.qemu.binary, flags = [] : List Text }
      , llvm = Some { prefix = llvmPrefix, build = llvmBuild }
      }

in  { id = "rv64-qemu"
    , config = cfg
    , toolchains = toolchains
    , build = moosk.mkBuild { id = "rv64-qemu", cfg = cfg, tc = toolchains, root = root }
    } : moosk.MooskVariant
