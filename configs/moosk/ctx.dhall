-- configs/moosk/ctx.dhall — the context every per-directory duild.dhall gets,
-- plus the helpers that turn source lists into targets.
--
-- Split out of configs/moosk.dhall so kernel/, lib/moosk/, user/, wasm/ and
-- lib/fs/ can each own their part of the graph: dhall has no import cycles, so
-- the directory files import this, and configs/moosk.dhall imports both.
--
-- Path convention: ninja runs every command with cwd = build/<id>/, so every
-- path in a recipe is relative to that directory. Repo files are spelled
-- `../../<repo-relative>` (ctx.root ++ "/" ++ p, or C.src), build outputs are
-- bare (`obj/config.o`). Nothing in build.ninja is absolute, so the checkout
-- can be moved and the build still works. The one exception is the host
-- toolchain (clang, ld.lld, cargo, ...), which is a property of the machine.
let duild = ../../utils/duild/duild.dhall
let tcLib = ../../utils/duild/toolchains.dhall
let Schema = ../schema.dhall

let Target = duild.Target
let Step = duild.Step

-- The repo root as seen from build/<id>/. Every recipe starts there.
let up = "../.."

-- What a per-directory file gets: the variant's config and toolchains, and the
-- repo root. `root` is relative (`../..`), never absolute.
let Ctx =
      { id : Text
      , cfg : Schema
      , tc : duild.Toolchains
      , root : Text
      }

-- a repo-relative path as a recipe sees it: C.src ctx "kernel" = "../../kernel"
let src = λ(ctx : Ctx) → λ(p : Text) → ctx.root ++ "/" ++ p

-- argv steps (see utils/duild/duild.dhall)
let step = duild.step
let stepIn = duild.stepIn

-- one shell recipe as a single Step (for the few recipes that genuinely need
-- a shell: pipelines, redirects); everything else is an argv step
let sh = λ(s : Text) → { exe = "/bin/sh", args = [ "-c", s ], dir = None Text } : Step
let shIn =
      λ(dir : Text) → λ(s : Text) → { exe = "/bin/sh", args = [ "-c", s ], dir = Some dir } : Step

-- List helpers (dhallx `++` is Text-only; List/map takes both type params up
-- front, so wrap it to read `map a b f xs`)
let append = λ(a : Type) → duild.listConcat a
let map = λ(a : Type) → λ(b : Type) → λ(f : a -> b) → λ(xs : List a) → List/map a b f xs
-- space-join a flag list back into one Text (env values such as RUSTFLAGS are
-- a single string, not an argv)
let join =
      λ(xs : List Text) →
        Optional/fold Text
          (List/fold Text xs (Optional Text)
            (λ(x : Text) → λ(r : Optional Text) →
                Some (Optional/fold Text r Text (λ(s : Text) → x ++ " " ++ s) x)
            )
            (None Text)
          )
          Text
          (λ(s : Text) → s)
          ""
let filterOn =
      λ(xs : List Text) → λ(f : Text -> Bool) →
        List/fold Text xs (List Text)
          (λ(x : Text) → λ(r : List Text) → append Text (if f x then [ x ] else ([] : List Text)) r)
          ([] : List Text)

-- clang's -MMD writes the depfile next to the object with the suffix swapped
-- (obj/x.o -> obj/x.d), not obj/x.o.d
let depOf = λ(objRel : Text) → Text/replace ".o" ".d" objRel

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

let cc = λ(ctx : Ctx) → (clangOf ctx.tc).cc
let cxx = λ(ctx : Ctx) → (clangOf ctx.tc).cxx
let ld = λ(ctx : Ctx) → (clangOf ctx.tc).ld
let ar = λ(ctx : Ctx) → (clangOf ctx.tc).ar
let objcopy = λ(ctx : Ctx) → tcLib.llvmPrefixBin ctx.tc ++ "/llvm-objcopy"
let dtc = λ(ctx : Ctx) → env:HOME as Text ++ "/dev/linux/scripts/dtc/dtc"
-- the duild binary, repo-relative: an input of every generated file, and the
-- generator the `generated` recipe runs
let duildBin = "build/duild/release/duild"
let duildCmd = λ(ctx : Ctx) → src ctx duildBin
let arch = λ(ctx : Ctx) → ctx.cfg.arch

-- QEMU argv. The schema keeps the machine/device flags, the cpu/memory counts
-- and the image arguments apart so the interactive targets can vary them
-- without string surgery on a single command line.
let qemuBinary = λ(ctx : Ctx) → ctx.cfg.qemu.binary
-- `$(BUILD)` in the schema's qemu args is the variant's build dir, which is
-- the recipe's cwd, so it renders as `.`
let substBuild = λ(ctx : Ctx) → λ(s : Text) → Text/replace "$(BUILD)" "." s
let qemuFlags =
      λ(ctx : Ctx) →
      λ(smp : Natural) →
        append Text
          (append Text ctx.cfg.qemu.flags
                  [ "-smp", Natural/show smp, "-m", ctx.cfg.qemu.mem ])
          (map Text Text (substBuild ctx) ctx.cfg.qemu.kernelArgs)
-- the 9p share carrying tests/fixture (the userspace bins duild links into it)
let shareFlags =
      λ(ctx : Ctx) →
        [ "-fsdev", "local,id=fsdev0,path=" ++ src ctx "tests/fixture" ++ ",security_model=none"
        , "-device", "virtio-9p-device,fsdev=fsdev0,mount_tag=share"
        ]
-- drop every occurrence of a flag from an argv list
let dropFlag =
      λ(f : Text) →
      λ(xs : List Text) →
        filterOn xs (λ(x : Text) → x != f)

-- flags, mirroring the old configs/mk.dhall + kernel|lib/moosk|user Makefiles
-- -Wundef: `#if MOOSK_CFG_FOO` with FOO undefined silently evaluates to 0, so
-- a config switch that is misspelled or not rendered turns the guarded code
-- off without a word. Make that an error.
let warnflags =
      [ "-Wall", "-Wextra", "-Werror", "-Wundef", "-Wno-c99-designator", "-Wno-gnu" ]
let opt = λ(ctx : Ctx) → if ctx.cfg.build.debug then "Og" else ctx.cfg.build.opt
let dbg = λ(ctx : Ctx) → if ctx.cfg.build.debug then "1" else "0"
let baseflags =
      λ(ctx : Ctx) →
        append Text warnflags
          [ "-" ++ opt ctx, "-g", "-ffreestanding", "-fno-builtin", "-fno-stack-protector" ]
-- -fno-c++-static-destructors: a freestanding kernel never runs static
-- destructors, and registering them would need __cxa_atexit
let cxxstd =
      [ "-fno-exceptions", "-fno-rtti", "-fno-threadsafe-statics"
      , "-fno-c++-static-destructors", "-nostdinc++"
      ]
let commonCxx =
      λ(ctx : Ctx) → append Text [ "-std=c++23" ] (append Text (baseflags ctx) cxxstd)
-- include roots are spelled from build/<id>/: `-I.` is the build dir (config.def,
-- wasm.h, fs.h), the rest are repo directories
let kernelFlags =
      λ(ctx : Ctx) →
        append Text
          (append Text (commonCxx ctx) ctx.cfg.archflags)
          [ "-flto=thin", "-MMD", "-MP", "-DMOOSK_DEBUG=" ++ dbg ctx
          , "-Wthread-safety", "-DCBINDGEN_FEATURE_KERNEL"
          , "-I" ++ src ctx ("kernel/arch/" ++ arch ctx), "-I" ++ src ctx "kernel"
          , "-I.", "-I" ++ src ctx "lib/moosk"
          ]
let libFlags =
      λ(ctx : Ctx) →
        append Text (append Text (commonCxx ctx) ctx.cfg.archflags)
          [ "-Og", "-Wthread-safety", "-I" ++ src ctx "lib", "-I" ++ src ctx "lib/moosk" ]
let userFlags =
      λ(ctx : Ctx) →
        append Text (append Text (commonCxx ctx) ctx.cfg.archflags)
          [ "-Wthread-safety", "-I" ++ src ctx "lib/moosk" ]
let rustflags =
      λ(ctx : Ctx) →
        if    arch ctx == "x86_64"
        then  [ "-C", "panic=abort", "-C", "target-feature=+sse,+sse2,-soft-float" ]
        else  [ "-C", "panic=abort" ]
let RustTC = { cargo : Text, rustc : Text, target : Text }
let rustOf =
      λ(ctx : Ctx) →
        Optional/fold RustTC ctx.tc.Rust RustTC (λ(r : RustTC) → r)
          { cargo = "cargo", rustc = "rustc", target = "" }
let rustTarget = λ(ctx : Ctx) → (rustOf ctx).target
let cargo = λ(ctx : Ctx) → (rustOf ctx).cargo

-- one kernel C++ compile edge; srcRepo is repo-root-relative
let ccObj =
      λ(ctx : Ctx) →
      λ(srcRepo : Text) →
        let rel = Text/replace "kernel/" "" srcRepo
        let objRel = "obj/" ++ Text/replace ".cc" ".o" rel
        in  duild.targetDefaults //
            { name = objRel
            , deps = [ "config.def", "wasm.h", "fs.h" ]
            , inputs = [ srcRepo ]
            , outputs = [ objRel ]
            , cmd =
                [ duild.step (cxx ctx)
                    (append Text (kernelFlags ctx)
                      [ "-c", src ctx srcRepo, "-o", objRel ])
                ]
            , depfile = Some (depOf objRel)
            , restat = True
            , compileFile = Some (src ctx srcRepo)
            }

let asmObj =
      λ(ctx : Ctx) →
      λ(srcRepo : Text) →
        let rel = Text/replace "kernel/" "" srcRepo
        let objRel = "obj/" ++ Text/replace ".S" ".o" rel
        in  duild.targetDefaults //
            { name = objRel
            , deps = [ "config.def" ]
            , inputs = [ srcRepo ]
            , outputs = [ objRel ]
            , cmd =
                [ duild.step (cc ctx)
                    (append Text ctx.cfg.archflags
                      [ "-MMD", "-MP", "-c", src ctx srcRepo, "-o", objRel ])
                ]
            , depfile = Some (depOf objRel)
            , restat = True
            }

-- shared lib/moosk sources compiled with the kernel's flags
let sharedObj =
      λ(ctx : Ctx) →
      λ(n : Text) →
        let objRel = "obj/shared/" ++ n ++ ".o"
        let srcRepo = "lib/moosk/" ++ n ++ ".cc"
        in  duild.targetDefaults //
            { name = objRel
            , deps = [ "config.def", "wasm.h", "fs.h" ]
            , inputs = [ srcRepo ]
            , outputs = [ objRel ]
            , cmd =
                [ duild.step (cxx ctx)
                    (append Text (kernelFlags ctx)
                      [ "-c", src ctx srcRepo, "-o", objRel ])
                ]
            , depfile = Some (depOf objRel)
            , restat = True
            , compileFile = Some (src ctx srcRepo)
            }

-- a dhall-generated file: the generator is a dhall function over the target
-- config, which lives inside the variant file (so the evaluation needs duild's
-- builtins, not plain dhallx). `--root` is the repo root as the recipe sees it;
-- duild chdirs there, so the generator and the `(./configs/...)` argument are
-- both repo-relative.
let generated =
      λ(ctx : Ctx) →
      λ(generator : Text) →
      λ(out : Text) →
        let variantFile = "configs/variants/" ++ ctx.id ++ ".dhall"
        in  duild.targetDefaults //
            { name = out
            , inputs =
                [ generator
                , "configs/schema.dhall"
                , "configs/base.dhall"
                , "configs/moosk.dhall"
                , variantFile
                , duildBin
                ]
            , outputs = [ out ]
            , cmd =
                [ sh
                    ( duildCmd ctx ++ " --root " ++ ctx.root ++ " text " ++ generator
                      ++ " '(./" ++ variantFile ++ ").config' > " ++ out
                    )
                ]
            }

-- cbindgen kernel header with the freestanding/extern-C post-process.
-- cbindgen takes the crate directory as its positional argument, so it runs
-- from the build dir like everything else.
let cbindgenHeader =
      λ(ctx : Ctx) →
      λ(dir : Text) →
      λ(crate : Text) →
      λ(out : Text) →
        duild.targetDefaults //
        { name = out
        , inputs = [ dir ++ "/kernel.rs", dir ++ "/Cargo.toml", dir ++ "/cbindgen.toml" ]
        , outputs = [ out ]
        , cmd =
            [ sh
                ( "cbindgen " ++ src ctx dir
                  ++ " --config " ++ src ctx (dir ++ "/cbindgen.toml")
                  ++ " --crate " ++ crate
                  ++ " --output " ++ out ++ ".raw"
                  ++ " && sed -e '/#include <stdarg.h>/d' -e '/#include <stdlib.h>/d'"
                  ++ " -e 's|^#include <stdint.h>|#include <stdint.h>\\n#ifdef __cplusplus\\nextern \"C\" {\\n#endif|' "
                  ++ out ++ ".raw > " ++ out
                  ++ " && printf '#ifdef __cplusplus\\n}\\n#endif\\n' >> " ++ out
                  ++ " && rm " ++ out ++ ".raw"
                )
            ]
        }

-- Rust staticlib for the kernel (nostd + panic=abort)
let rustStaticlib =
      λ(ctx : Ctx) →
      λ(dir : Text) →
      λ(crate : Text) →
      λ(outRel : Text) →
      λ(srcGlobs : List Text) →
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
                  [ { mapKey = "CARGO_TARGET_DIR", mapValue = outDir }
                  , { mapKey = "RUSTFLAGS", mapValue = join (rustflags ctx) }
                  ]
            , cmd =
                [ duild.step (cargo ctx)
                    [ "build", "--release", "--no-default-features", "--features", "kernel"
                    , "--target", rustTarget ctx
                    , "--manifest-path", src ctx (dir ++ "/Cargo.toml")
                    ]
                , duild.step "cp"
                    [ outDir ++ "/" ++ rustTarget ctx ++ "/release/lib" ++ crate ++ ".a"
                    , outRel
                    ]
                ]
            }

-- the merge base for every target (see utils/duild/duild.dhall)
let defaults = duild.targetDefaults

-- the two filesystem builtins duild registers (repo-root-relative patterns)
let glob = duild.glob
let exists = duild/fs/exists

-- a phony target (no outputs, no command)
let phony =
      λ(name : Text) →
      λ(deps : List Text) →
        duild.targetDefaults // { name = name, deps = deps }

in  { Ctx, up, src, sh, shIn, step, stepIn, append, map, join, filterOn, glob, exists, defaults, Target, Step
    , cc, cxx, ld, ar, objcopy, dtc, duildBin, duildCmd, arch
    , qemuBinary, substBuild, qemuFlags, shareFlags, dropFlag
    , kernelFlags, libFlags, userFlags, rustflags, rustTarget, cargo
    , ccObj, asmObj, sharedObj, generated, cbindgenHeader, rustStaticlib, phony
    }
