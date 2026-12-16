-- configs/ci/rv64-qemu-ci.dhall — the GitHub CI variant: the rv64-qemu config
-- with Linux/Alpine-friendly toolchain paths (system clang/lld/llvm/dtc instead
-- of Homebrew + ~/dev/linux) and a /chosen/moos,ci-wasm property, so the
-- kernel auto-runs user/hello-wasm/hello.wasm from the 9p share at boot and
-- powers off (QEMU exits on the virt test device).
--
-- It deliberately lives OUTSIDE configs/variants/: `make all` builds exactly
-- the three dev variants, CI builds this one explicitly with
-- `duild build configs/ci/rv64-qemu-ci.dhall`.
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
            -- guest VFS path: the 9p share (mount_tag=hostshare) is mounted at
            -- /, and CI shares <repo>/user, so the module sits at
            -- /hello-wasm/hello.wasm inside the guest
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
