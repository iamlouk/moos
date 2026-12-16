-- configs/ci/rv64-qemu-ci.dhall — the rv64-qemu config with system toolchain
-- paths plus a /chosen/moos,ci-wasm property, so the kernel auto-runs the CI
-- wasm module at boot and powers off. Outside configs/variants/ on purpose:
-- `make all` builds only the dev variants.
let duild = ../../utils/duild/duild.dhall
let moosk = ../../duild.dhall
let rv64 = ../variants/rv64-qemu.dhall
let variantFile = "configs/ci/rv64-qemu-ci.dhall"
let toolchains : duild.Toolchains =
      { clang =
        Some
          { cc = "clang"
          , cxx = "clang"
          , ld = "ld.lld"
          , ar = "llvm-ar"
          , flags = [] : List Text
          }
      , GCC = None duild.Clang
      , Rust =
        Some
          { cargo = "cargo"
          , rustc = "rustc"
          , target = "riscv64gc-unknown-none-elf"
          }
      , QEMU = Some { binary = "qemu-system-riscv64", flags = [] : List Text }
      , llvm = Some { prefix = "/usr", build = "/usr" }
      , dtc = Some "dtc"
      }
let cfg =
      rv64.config //
        { dev =
          rv64.config.dev //
            {
            -- CI shares <repo>/user as /, so the module is /hello-wasm/hello.wasm
            chosen_props =
              [{ key = "moosk,ci-wasm", value = "/hello-wasm/hello.wasm" }]
            }
        }
in ({ id = "rv64-qemu-ci"
    , config = cfg
    , toolchains = toolchains
    , build =
      moosk.mkBuild
        { id = "rv64-qemu-ci"
        , cfg = cfg
        , tc = toolchains
        , variant = variantFile
        }
    } : moosk.MooskVariant)
