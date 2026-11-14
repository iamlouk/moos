-- lib/fs/duild.dhall — the Rust filesystem crate: cbindgen header, the
-- staticlib the kernel links against (with fs's allocator/panic shims weakened
-- so wasm's win at link time — both crates are nostd and define the same lang
-- items), and the host CLI tool the fat32/ext2 test suites drive.
let C = ../../configs/moosk/ctx.dhall

let duild = ../../utils/duild/duild.dhall

in  λ(ctx : C.Ctx) →
      let inputs =
            C.append
              Text
              (C.globAll [ "lib/fs/*.rs", "lib/fs/fat32/*.rs" ])
              [ "lib/fs/Cargo.toml", "lib/fs/Cargo.lock" ]

      let weaken =
            [ C.step
                (C.objcopy ctx)
                [ "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc12___rust_alloc"
                , "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc14___rust_dealloc"
                , "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc14___rust_realloc"
                , "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc19___rust_alloc_zeroed"
                , "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc26___rust_alloc_error_handler"
                , "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc17rust_begin_unwind"
                , "fs-kernel/libmoos_fs.a"
                ]
            ]

      let fsABase =
            C.cargoTarget
              (C.kernelCargo ctx "lib/fs" "fs-kernel")
              "fs-kernel/libmoos_fs.a"
              inputs
              "fs-kernel/libmoos_fs.a"
              "libmoos_fs.a"

      let header = C.cbindgenHeader ctx "lib/fs" "moos-fs" "fs.h"

      let staticlib = fsABase ⫽ { cmd = C.append C.Step fsABase.cmd weaken }

      let host = C.hostCargo ctx "lib/fs" "../host/fs"

      let cli =
            C.cargoTarget
              host
              (duild.cargoArtifact host "moos-fs")
              inputs
              (duild.cargoArtifact host "moos-fs")
              "moos-fs"

      in  { targets = [ header, staticlib, cli ], header, staticlib, cli }
