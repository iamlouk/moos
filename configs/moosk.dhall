-- configs/moosk.dhall — moosk-specific duild build-graph library.
-- Project-agnostic schemas live in utils/duild/*.dhall; this file turns a
-- moosk target config (configs/schema.dhall) + toolchains into the duild
-- Build graph (one ninja edge per file).
--
-- Byte-identical-artifact convention: compile/link recipes run via
-- `cd <root>/<dir> && <tool> <flags> -c <dir-relative-src> -o <abs-out>`,
-- exactly mirroring the legacy Makefiles (DWARF comp_dir/file paths must
-- match; verified: the -o path does NOT affect object bytes, source
-- spelling and comp_dir DO). Ninja itself runs with cwd = build/<id>/;
-- inputs are repo-root-relative (renderer prefixes ../../), outputs are
-- build-dir-relative.

let duild = ../utils/duild/duild.dhall
let tcLib = ../utils/duild/toolchains.dhall
let Schema = ./schema.dhall

let Env = duild.Env
let Step = duild.Step
let Target = duild.Target

let MooskVariant =
      { id : Text
      , config : Schema
      , toolchains : duild.Toolchains
      , build : duild.Build
      }

let Args =
      { id : Text
      , cfg : Schema
      , tc : duild.Toolchains
      , root : Text
      }

-- one shell recipe as a single Step
let sh = λ(s : Text) → { exe = "/bin/sh", args = [ "-c", s ] } : Step

-- List helpers (dhallx `++` is Text-only; List/map takes both type params
-- up front, so wrap it to read `map a b f xs`)
let append = λ(a : Type) → duild.listConcat a
let map = λ(a : Type) → λ(b : Type) → λ(f : a -> b) → λ(xs : List a) → List/map a b f xs
let join = λ(xs : List Text) → List/fold Text xs Text (λ(x : Text) → λ(r : Text) → " " ++ x ++ r) ""
let filterOn =
      λ(xs : List Text) → λ(f : Text -> Bool) →
        List/fold Text xs (List Text)
          (λ(x : Text) → λ(r : List Text) → append Text (if f x then [ x ] else ([] : List Text)) r)
          ([] : List Text)

let contains = λ(needle : Text) → λ(h : Text) → Text/replace needle "" h != h

-- tool paths from the toolchains record (single source of truth)
let ClangTC = { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
let clangOf =
      λ(tc : duild.Toolchains) →
        Optional/fold
          ClangTC
          tc.clang
          ClangTC
          (λ(c : ClangTC) → c)
          { cc = "clang", cxx = "clang", ld = "ld.lld", ar = "ar", flags = [] : List Text }

-- Build the full moosk target graph for one variant
let mkBuild : Args -> duild.Build =
      λ(a : Args) →
        let id = a.id
        let cfg = a.cfg
        let tc = a.tc
        let root = a.root
        -- absolute build dir for this variant
        let b = root ++ "/build/" ++ id
        let clang = clangOf tc
        let cc = clang.cc
        let cxx = clang.cxx
        let ld = clang.ld
        let ar = clang.ar
        let objcopy = tcLib.llvmPrefixBin tc ++ "/llvm-objcopy"
        let dtc = env:HOME as Text ++ "/dev/linux/scripts/dtc/dtc"
        let duildBin = root ++ "/build/duild/release/duild"
        let arch = cfg.arch

        -- flags, mirroring configs/mk.dhall + kernel|lib/moosk|user Makefiles
        -- -Wundef: `#if MOOSK_CFG_FOO` with FOO undefined silently evaluates
        -- to 0, so a config switch that is misspelled or not rendered turns
        -- the guarded code off without a word. Make that an error.
        let warnflags = "-Wall -Wextra -Werror -Wundef -Wno-c99-designator -Wno-gnu"
        let opt = if cfg.build.debug then "Og" else cfg.build.opt
        let dbg = if cfg.build.debug then "1" else "0"
        let baseflags =
              warnflags ++ " -" ++ opt ++ " -g -ffreestanding -fno-builtin -fno-stack-protector"
        -- -fno-c++-static-destructors: a freestanding kernel never runs
        -- static destructors, and registering them would need __cxa_atexit
        let cxxstd =
              "-fno-exceptions -fno-rtti -fno-threadsafe-statics -fno-c++-static-destructors -nostdinc++"
        let commonCxx = "-std=c++23 " ++ baseflags ++ " " ++ cxxstd
        let kernelFlags =
              commonCxx
            ++ " " ++ cfg.archflags
            ++ " -flto=thin -MMD -MP -DMOOSK_DEBUG=" ++ dbg
            ++ " -Wthread-safety -DCBINDGEN_FEATURE_KERNEL"
            ++ " -Iarch/" ++ arch ++ " -I. -I" ++ b ++ " -I../lib/moosk"
        let libFlags = commonCxx ++ " " ++ cfg.archflags ++ " -Og -Wthread-safety -I.. -I."
        let userFlags = commonCxx ++ " " ++ cfg.archflags ++ " -Wthread-safety -I../lib/moosk"
        let rustflags =
              if arch == "x86_64"
              then  "-C panic=abort -C target-feature=+sse,+sse2,-soft-float"
              else  "-C panic=abort"
        let rustTarget =
              Optional/fold
                { cargo : Text, rustc : Text, target : Text }
                tc.Rust
                Text
                (λ(r : { cargo : Text, rustc : Text, target : Text }) → r.target)
                ""

        -- driver sources gated by cfg.drivers (same switch list as configs/mk.dhall)
        let d = cfg.drivers
        let driverSrcs =
              [ { on = d.uart_ns16550a, src = "drivers/uart/ns16550a/ns16550a.cc" }
              , { on = d.uart_ns16550a_pio, src = "drivers/uart/ns16550a_pio/ns16550a_pio.cc" }
              , { on = d.uart_pl011, src = "drivers/uart/pl011/pl011.cc" }
              , { on = d.virtio, src = "drivers/virtio/virtio.cc" }
              , { on = d.virtio_mmio, src = "drivers/virtio/virtio_mmio.cc" }
              , { on = d.virtio_pci, src = "drivers/virtio/virtio_pci.cc" }
              , { on = d.vserial, src = "drivers/virtio/vserial.cc" }
              , { on = d.rng, src = "drivers/virtio/vrng.cc" }
              , { on = d.p9, src = "fs/9p/9p.cc" }
              , { on = d.block, src = "drivers/block/block.cc" }
              , { on = d.virtio_blk, src = "drivers/virtio/vblk.cc" }
              , { on = d.rust_fs, src = "fs/rust.cc" }
              , { on = d.gpu, src = "drivers/virtio/vgpu.cc" }
              , { on = d.gpu, src = "drivers/display/bochs-display.cc" }
              , { on = d.kbd, src = "drivers/virtio/vkbd.cc" }
              ]
        let srcExtra =
              List/fold { on : Bool, src : Text } driverSrcs (List Text)
                (λ(e : { on : Bool, src : Text }) → λ(r : List Text) → append Text (if e.on then [ e.src ] else ([] : List Text)) r)
                ([] : List Text)

        -- kernel sources (repo-root-relative)
        let ccSrcs =
              append Text (duild.glob "kernel/*.cc")
            (append Text [ "kernel/fs/fs.cc" ]
            (append Text (duild.glob ("kernel/arch/" ++ arch ++ "/*.cc"))
                    (map Text Text (λ(s : Text) → "kernel/" ++ s) srcExtra)))
        let asmSrcs = duild.glob ("kernel/arch/" ++ arch ++ "/*.S")
        let sharedNames = [ "alloc", "printf", "string", "new" ]

        -- one C++ compile edge; srcRepo repo-root-relative, runs from kernel/
        let ccObj =
              λ(srcRepo : Text) →
                let rel = Text/replace "kernel/" "" srcRepo
                let objRel = "obj/" ++ Text/replace ".cc" ".o" rel
                in  duild.targetDefaults //
                    { name = objRel
                    , deps = [ "config.def", "wasm.h", "fs.h" ]
                    , inputs = [ srcRepo ]
                    , outputs = [ objRel ]
                    , cmd =
                        [ sh
                            ( "cd " ++ root ++ "/kernel && " ++ cxx ++ " " ++ kernelFlags
                              ++ " -c " ++ rel ++ " -o " ++ b ++ "/" ++ objRel
                            )
                        ]
                    , depfile = Some (objRel ++ ".d")
                    , restat = True
                    , compileFile = Some rel
                    }
        let asmObj =
              λ(srcRepo : Text) →
                let rel = Text/replace "kernel/" "" srcRepo
                let objRel = "obj/" ++ Text/replace ".S" ".o" rel
                in  duild.targetDefaults //
                    { name = objRel
                    , deps = [ "config.def" ]
                    , inputs = [ srcRepo ]
                    , outputs = [ objRel ]
                    , cmd =
                        [ sh
                            ( "cd " ++ root ++ "/kernel && " ++ cc ++ " " ++ cfg.archflags
                              ++ " -MMD -MP -c " ++ rel ++ " -o " ++ b ++ "/" ++ objRel
                            )
                        ]
                    , depfile = Some (objRel ++ ".d")
                    , restat = True
                    }
        -- shared lib/moosk sources compile from kernel/ with ../lib/moosk/ paths
        let sharedObj =
              λ(n : Text) →
                let objRel = "obj/shared/" ++ n ++ ".o"
                in  duild.targetDefaults //
                    { name = objRel
                    , deps = [ "config.def", "wasm.h", "fs.h" ]
                    , inputs = [ "lib/moosk/" ++ n ++ ".cc" ]
                    , outputs = [ objRel ]
                    , cmd =
                        [ sh
                            ( "cd " ++ root ++ "/kernel && " ++ cxx ++ " " ++ kernelFlags
                              ++ " -c ../lib/moosk/" ++ n ++ ".cc -o " ++ b ++ "/" ++ objRel
                            )
                        ]
                    , depfile = Some (objRel ++ ".d")
                    , restat = True
                    , compileFile = Some ("../lib/moosk/" ++ n ++ ".cc")
                    }

        let kObjTargets = map Text Target ccObj ccSrcs
        let aObjTargets = map Text Target asmObj asmSrcs
        let sObjTargets = map Text Target sharedObj sharedNames
        let allObjTargets = append Target kObjTargets (append Target aObjTargets sObjTargets)
        let objRels = map Target Text (λ(t : Target) → t.name) allObjTargets
        let objsAbs = join (map Text Text (λ(o : Text) → b ++ "/" ++ o) objRels)

        -- generated dhall-driven files: the generator is a dhall function over
        -- the target config, which lives inside the variant file (so the
        -- evaluation needs duild's builtins, not plain dhallx)
        let variantFile = "configs/variants/" ++ id ++ ".dhall"
        let genInputs =
              [ "configs/schema.dhall", "configs/base.dhall", "configs/moosk.dhall"
              , variantFile, duildBin
              ]
        let generated =
              λ(generator : Text) → λ(out : Text) →
                duild.targetDefaults //
                  { name = out
                  , inputs = append Text [ generator ] genInputs
                  , outputs = [ out ]
                  , cmd =
                      [ sh
                          ( "cd " ++ root ++ " && " ++ duildBin ++ " --root . text " ++ generator
                            ++ " '(./" ++ variantFile ++ ").config' > " ++ b ++ "/" ++ out
                          )
                      ]
                  }
        let configDef = generated "configs/def.dhall" "config.def"
        let dts = generated "configs/dts.dhall" "moos.dts"
        let dtb =
              duild.targetDefaults //
                { name = "moos.dtb"
                , deps = [ "moos.dts" ]
                , outputs = [ "moos.dtb" ]
                , cmd = [ { exe = dtc, args = [ "-I", "dts", "-O", "dtb", "-o", "moos.dtb", "moos.dts" ] } ]
                }

        -- cbindgen kernel headers (wasm.h, fs.h) with the freestanding/extern-C post-process
        let cbindgenHeader =
              λ(dir : Text) → λ(crate : Text) → λ(out : Text) →
                duild.targetDefaults //
                  { name = out
                  , inputs = [ dir ++ "/kernel.rs", dir ++ "/Cargo.toml", dir ++ "/cbindgen.toml" ]
                  , outputs = [ out ]
                  , cmd =
                      [ sh
                          ( "cd " ++ root ++ "/" ++ dir
                            ++ " && cbindgen --config cbindgen.toml --crate " ++ crate
                            ++ " --output " ++ b ++ "/" ++ out ++ ".raw"
                            ++ " && sed -e '/#include <stdarg.h>/d' -e '/#include <stdlib.h>/d'"
                            ++ " -e 's|^#include <stdint.h>|#include <stdint.h>\\n#ifdef __cplusplus\\nextern \"C\" {\\n#endif|' "
                            ++ b ++ "/" ++ out ++ ".raw > " ++ b ++ "/" ++ out
                            ++ " && printf '#ifdef __cplusplus\\n}\\n#endif\\n' >> " ++ b ++ "/" ++ out
                            ++ " && rm " ++ b ++ "/" ++ out ++ ".raw"
                          )
                      ]
                  }
        let wasmH = cbindgenHeader "wasm" "moos-wasm" "wasm.h"
        let fsH = cbindgenHeader "lib/fs" "moos-fs" "fs.h"

        -- Rust staticlibs for the kernel (nostd + panic=abort), mirroring the
        -- root Makefile's wasm-kernel / fs-kernel targets
        let rustStaticlib =
              λ(dir : Text) → λ(crate : Text) → λ(outRel : Text) → λ(srcGlobs : List Text) →
                let outDir = Text/replace ".a" "" outRel
                in  duild.targetDefaults //
                    { name = outRel
                    , inputs =
                        append Text
                          (List/fold Text srcGlobs (List Text) (λ(g : Text) → λ(r : List Text) → append Text (duild.glob g) r) ([] : List Text))
                          [ dir ++ "/Cargo.toml", dir ++ "/cbindgen.toml" ]
                    , outputs = [ outRel ]
                    , env =
                        Map/fromList Text Text
                          [ { mapKey = "CARGO_TARGET_DIR", mapValue = b ++ "/" ++ outDir }
                          , { mapKey = "RUSTFLAGS", mapValue = rustflags }
                          ]
                    , cmd =
                        [ sh
                            ( "cargo build --release --no-default-features --features kernel --target "
                              ++ rustTarget ++ " --manifest-path " ++ root ++ "/" ++ dir ++ "/Cargo.toml"
                              ++ " && cp " ++ b ++ "/" ++ outDir ++ "/" ++ rustTarget ++ "/release/lib"
                              ++ crate ++ ".a " ++ b ++ "/" ++ outRel
                            )
                        ]
                    }
        let wasmA = rustStaticlib "wasm" "moos_wasm" "wasm-kernel/libmoos_wasm.a" [ "wasm/*.rs", "wasm/arch/*.rs" ]
        -- weaken fs's allocator/panic shims so wasm's win at link time
        let fsWeaken =
              [ { exe = objcopy
                , args =
                    [ "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc12___rust_alloc"
                    , "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc14___rust_dealloc"
                    , "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc14___rust_realloc"
                    , "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc19___rust_alloc_zeroed"
                    , "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc26___rust_alloc_error_handler"
                    , "--weaken-symbol=_RNvCs1njKG4L9aB3_7___rustc17rust_begin_unwind"
                    , b ++ "/fs-kernel/libmoos_fs.a"
                    ]
                } : Step
              ]
        let fsABase = rustStaticlib "lib/fs" "moos_fs" "fs-kernel/libmoos_fs.a" [ "lib/fs/*.rs", "lib/fs/fat32/*.rs" ]
        let fsA = fsABase // { cmd = append Step fsABase.cmd fsWeaken }

        -- kernel link (+ flat binary image on x86_64)
        let kernelLink =
              duild.targetDefaults //
                { name = "moosk"
                , deps = append Text objRels [ "wasm-kernel/libmoos_wasm.a", "fs-kernel/libmoos_fs.a" ]
                , inputs = [ "kernel/arch/" ++ arch ++ "/linker.ld" ]
                , outputs = [ "moosk" ]
                , cmd =
                    [ sh
                        ( "cd " ++ root ++ "/kernel && " ++ ld ++ " " ++ cfg.ldarchflags
                          ++ " -Tarch/" ++ arch ++ "/linker.ld -o " ++ b ++ "/moosk"
                          ++ objsAbs ++ " " ++ b ++ "/wasm-kernel/libmoos_wasm.a " ++ b ++ "/fs-kernel/libmoos_fs.a"
                        )
                    ]
                }
        let flatImage : List Target =
              if arch == "x86_64"
              then
                [ duild.targetDefaults //
                    { name = "moosk.bin"
                    , deps = [ "moosk" ]
                    , outputs = [ "moosk.bin" ]
                    , cmd =
                        [ sh
                            ( "cd " ++ root ++ "/kernel && " ++ objcopy ++ " -O binary "
                              ++ b ++ "/moosk " ++ b ++ "/moosk.bin"
                            )
                        ]
                    }
                ] : List Target
              else  [] : List Target

        -- libmoosk.a (user-space support lib)
        let libNames = [ "string", "userio", "alloc", "provider", "printf", "new" ]
        let libObj =
              λ(n : Text) →
                duild.targetDefaults //
                  { name = "lib/" ++ n ++ ".o"
                  , inputs = [ "lib/moosk/" ++ n ++ ".cc" ]
                  , outputs = [ "lib/" ++ n ++ ".o" ]
                  , cmd =
                      [ sh
                          ( "cd " ++ root ++ "/lib/moosk && " ++ cxx ++ " " ++ libFlags
                            ++ " -c " ++ n ++ ".cc -o " ++ b ++ "/lib/" ++ n ++ ".o"
                          )
                      ]
                  , compileFile = Some (n ++ ".cc")
                  }
        let libObjs = map Text Target libObj libNames
        let libA =
              duild.targetDefaults //
                { name = "lib/libmoosk.a"
                , deps = map Target Text (λ(t : Target) → t.name) libObjs
                , outputs = [ "lib/libmoosk.a" ]
                , cmd =
                    [ sh
                        ( "cd " ++ root ++ "/lib/moosk && " ++ ar ++ " rcs " ++ b ++ "/lib/libmoosk.a"
                          ++ join (map Text Text (λ(n : Text) → b ++ "/lib/" ++ n ++ ".o") libNames)
                        )
                    ]
                }
        let crt0 =
              duild.targetDefaults //
                { name = "user/crt0.o"
                , inputs = [ "user/crt0.S" ]
                , outputs = [ "user/crt0.o" ]
                , cmd =
                    [ sh
                        ( "cd " ++ root ++ "/user && " ++ cc ++ " " ++ cfg.archflags
                          ++ " -c crt0.S -o " ++ b ++ "/user/crt0.o"
                        )
                    ]
                }

        -- user ELFs: one per user/<app>/<app>.cc, linked into build/<id>/ then
        -- hardlinked into the 9p share tests/fixture/bin/<arch>/ (QEMU 9p does
        -- not follow symlinks)
        let appDirs =
              filterOn (duild.glob "user/*") (λ(e : Text) → duild/fs/exists (e ++ "/" ++ Text/replace "user/" "" e ++ ".cc"))
        let apps = filterOn (map Text Text (λ(x : Text) → Text/replace "user/" "" x) appDirs) (λ(x : Text) → x != "snake-wasm")
        let appElf =
              λ(app : Text) →
                let src = app ++ "/" ++ app ++ ".cc"
                let outRel = "user/" ++ app ++ ".elf"
                in  duild.targetDefaults //
                    { name = outRel
                    , deps = [ "lib/libmoosk.a", "user/crt0.o" ]
                    , inputs = [ "user/" ++ src, "user/user.ld" ]
                    , outputs = [ outRel ]
                    , cmd =
                        [ sh
                            ( "cd " ++ root ++ "/user && " ++ cxx ++ " " ++ userFlags
                              ++ " -c " ++ src ++ " -o " ++ b ++ "/user/" ++ app ++ ".o"
                              ++ " && " ++ ld ++ " " ++ cfg.ldarchflags ++ " -Tuser.ld -o " ++ b ++ "/" ++ outRel
                              ++ " " ++ b ++ "/user/" ++ app ++ ".o " ++ b ++ "/user/crt0.o " ++ b ++ "/lib/libmoosk.a"
                            )
                        ]
                    , compileFile = Some src
                    }
        let appLinkName = λ(app : Text) → "../../tests/fixture/bin/" ++ arch ++ "/" ++ app
        let appLink =
              λ(app : Text) →
                let dest = appLinkName app
                in  duild.targetDefaults //
                    { name = dest
                    , deps = [ "user/" ++ app ++ ".elf" ]
                    , outputs = [ dest ]
                    , cmd =
                        [ sh
                            ( "mkdir -p " ++ root ++ "/tests/fixture/bin/" ++ arch
                              ++ " && ln -f " ++ b ++ "/user/" ++ app ++ ".elf "
                              ++ root ++ "/tests/fixture/bin/" ++ arch ++ "/" ++ app
                            )
                        ]
                    }
        let appTargets = append Target (map Text Target appElf apps) (map Text Target appLink apps)

        -- freestanding wasm32 snake module, linked into the share root
        let snakeWasm =
              duild.targetDefaults //
                { name = "snake-wasm.wasm"
                , inputs = [ "user/snake-wasm/snake-wasm.cc" ]
                , outputs = [ "snake-wasm.wasm" ]
                , cmd =
                    [ sh
                        ( "cd " ++ root ++ "/user && " ++ cxx
                          ++ " --target=wasm32-unknown-unknown -O2 -g -nostdlib"
                          ++ " -Wl,--no-entry -Wl,--export=_start -o " ++ b ++ "/snake-wasm.wasm"
                          ++ " snake-wasm/snake-wasm.cc"
                        )
                    ]
                }
        let snakeWasmLink =
              let dest = "../../tests/fixture/bin/snake-wasm.wasm"
              in  duild.targetDefaults //
                    { name = dest
                    , deps = [ "snake-wasm.wasm" ]
                    , outputs = [ dest ]
                    , cmd =
                        [ sh
                            ( "mkdir -p " ++ root ++ "/tests/fixture/bin"
                              ++ " && ln -f " ++ b ++ "/snake-wasm.wasm " ++ root ++ "/tests/fixture/bin/snake-wasm.wasm"
                            )
                        ]
                    }

        let kernelPhony =
              duild.targetDefaults //
                { name = "kernel", deps = append Text [ "moosk" ] (map Target Text (λ(t : Target) → t.name) flatImage) }
        let dtbPhony = duild.targetDefaults // { name = "dtb", deps = [ "moos.dtb" ] }
        let userPhony =
              duild.targetDefaults //
                { name = "user"
                , deps = append Text (map Text Text appLinkName apps) [ snakeWasmLink.name ]
                }
        let all =
              duild.targetDefaults //
                { name = "all", deps = [ "kernel", "dtb", "user" ] }

        in  { rootEnv = tcLib.toEnv tc
            , targets =
                append Target
                  [ configDef, dts, dtb, wasmH, fsH, wasmA, fsA, kernelLink ]
                  (append Target flatImage
                  (append Target allObjTargets
                  (append Target libObjs
                  (append Target [ libA, crt0 ]
                  (append Target appTargets
                          [ snakeWasm, snakeWasmLink, kernelPhony, dtbPhony, userPhony, all ])))))
            , default = [ "all" ]
            }

in  { MooskVariant, Args, mkBuild }
