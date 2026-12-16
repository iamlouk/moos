-- configs/moosk/ctx.dhall — the context every per-directory duild.dhall gets,
-- plus the helpers that turn source lists into targets; nothing in
-- build.ninja is absolute, so the checkout stays movable.
let duild = ../../utils/duild/duild.dhall
let tcLib = ../../utils/duild/toolchains.dhall
let Schema = ../schema.dhall
let Target = duild.Target
let Step = duild.Step
let Dep = duild.Dep
let dep = duild.dep
let up = "../.."
let Ctx =
      { id : Text
      , cfg : Schema
      , tc : duild.Toolchains
      , root : Text
      -- the variant file this build renders (not always in configs/variants/)
      , variantFile : Text
      }
let src = λ(ctx : Ctx) -> λ(p : Text) -> ctx.root ++ "/" ++ p
let Shared =
      { configDef : Target
      , wasmHeader : Target
      , fsHeader : Target
      , wasmLib : Target
      , fsLib : Target
      , libmoosk : Target
      }
let step = duild.step
let stepIn = duild.stepIn
let sh =
      λ(s : Text) -> ({ exe = "/bin/sh", args = ["-c", s], dir = None Text } : Step)
let shIn =
      λ(dir : Text) ->
        λ(s : Text) -> ({ exe = "/bin/sh", args = ["-c", s], dir = Some dir } : Step)
let append = λ(a : Type) -> List/append a
let map =
      λ(a : Type) ->
        λ(b : Type) -> λ(f : a -> b) -> λ(xs : List a) -> List/map a b f xs
let join = duild.joinText
let filterOn =
      λ(xs : List Text) ->
        λ(f : Text -> Bool) ->
          List/fold Text xs (List Text)
            (λ(x : Text) ->
              λ(r : List Text) -> append Text (if f x then [x] else [] : List Text) r)
            ([] : List Text)
let depOf = λ(objRel : Text) -> Text/replace ".o" ".d" objRel
let ClangTC = duild.Clang
let clangOf =
      λ(tc : duild.Toolchains) ->
        Optional/fold ClangTC tc.clang ClangTC (λ(c : ClangTC) -> c)
          { cc = "clang"
          , cxx = "clang"
          , ld = "ld.lld"
          , ar = "ar"
          , flags = [] : List Text
          }
let cc = λ(ctx : Ctx) -> (clangOf ctx.tc).cc
let cxx = λ(ctx : Ctx) -> (clangOf ctx.tc).cxx
let ld = λ(ctx : Ctx) -> (clangOf ctx.tc).ld
let ar = λ(ctx : Ctx) -> (clangOf ctx.tc).ar
let llvmPrefix =
      λ(ctx : Ctx) -> Text/replace "/bin" "" (tcLib.llvmPrefixBin ctx.tc)
let llvmPrefixTool =
      λ(ctx : Ctx) -> λ(name : Text) -> tcLib.llvmPrefixBin ctx.tc ++ "/" ++ name
let llvmTool = λ(ctx : Ctx) -> λ(name : Text) -> tcLib.llvmTool ctx.tc name
let llvmBuildBin = λ(ctx : Ctx) -> tcLib.llvmBin ctx.tc
let objcopy = λ(ctx : Ctx) -> llvmPrefixTool ctx "llvm-objcopy"
let hostCxx = λ(ctx : Ctx) -> llvmPrefixTool ctx "clang++"
let dtc =
      λ(ctx : Ctx) ->
        Optional/fold Text ctx.tc.dtc Text (λ(d : Text) -> d)
          (env:HOME as Text ++ "/dev/linux/scripts/dtc/dtc")
let duildBin = "build/duild/release/duild"
let duildCmd = λ(ctx : Ctx) -> src ctx duildBin
let arch = λ(ctx : Ctx) -> ctx.cfg.arch
let qemuBinary = λ(ctx : Ctx) -> ctx.cfg.qemu.binary
let substBuild = λ(ctx : Ctx) -> λ(s : Text) -> Text/replace "\$(BUILD)" "." s
let qemuFlags =
      λ(ctx : Ctx) ->
        λ(smp : Natural) ->
          append Text
            (append Text ctx.cfg.qemu.flags
              ["-smp", Natural/show smp, "-m", ctx.cfg.qemu.mem])
            (map Text Text (substBuild ctx) ctx.cfg.qemu.kernelArgs)
let shareFlags =
      λ(ctx : Ctx) ->
        [ "-fsdev"
        , "local,id=fsdev0,path=" ++ src ctx "tests/fixture" ++
            ",security_model=none"
        , "-device"
        , "virtio-9p-device,fsdev=fsdev0,mount_tag=share"
        ]
let dropFlag =
      λ(f : Text) -> λ(xs : List Text) -> filterOn xs (\x : Text -> x != f)
let warnflags =
      [ "-Wall"
      , "-Wextra"
      , "-Werror"
      , "-Wundef"
      , "-Wno-c99-designator"
      , "-Wno-gnu"
      ]
let opt = λ(ctx : Ctx) -> if ctx.cfg.build.debug then "Og" else ctx.cfg.build.opt
let dbg = λ(ctx : Ctx) -> if ctx.cfg.build.debug then "1" else "0"
let baseflags =
      λ(ctx : Ctx) ->
        append Text warnflags
          [ "-" ++ opt ctx
          , "-g"
          , "-ffreestanding"
          , "-fno-builtin"
          , "-fno-stack-protector"
          ]
let cxxstd =
      [ "-fno-exceptions"
      , "-fno-rtti"
      , "-fno-threadsafe-statics"
      , "-fno-c++-static-destructors"
      , "-nostdinc++"
      ]
let commonCxx =
      λ(ctx : Ctx) -> append Text ["-std=c++23"] (append Text (baseflags ctx) cxxstd)
let kernelFlags =
      λ(ctx : Ctx) ->
        append Text (append Text (commonCxx ctx) ctx.cfg.archflags)
          [ "-flto=thin"
          , "-MMD"
          , "-MP"
          , "-DMOOSK_DEBUG=" ++ dbg ctx
          , "-Wthread-safety"
          , "-DCBINDGEN_FEATURE_KERNEL"
          , "-I" ++ src ctx ("kernel/arch/" ++ arch ctx)
          , "-I" ++ src ctx "kernel"
          , "-I."
          , "-I" ++ src ctx "lib/moosk"
          ]
-- user images are PIC: the loader places them at the platform user base
let picFlags = ["-fPIE"]
let libFlags =
      λ(ctx : Ctx) ->
        append Text (append Text (commonCxx ctx) ctx.cfg.archflags)
          (append Text picFlags
            [ "-Og"
            , "-Wthread-safety"
            , "-I" ++ src ctx "lib"
            , "-I" ++ src ctx "lib/moosk"
            ])
let userFlags =
      λ(ctx : Ctx) ->
        append Text (append Text (commonCxx ctx) ctx.cfg.archflags)
          (append Text picFlags ["-Wthread-safety", "-I" ++ src ctx "lib/moosk"])
-- x86_64-unknown-none defaults to +soft-float, which the wasm crate cannot
-- lower at -O3, so hardware FP (SSE2) must stay enabled for Rust (C keeps
-- -msoft-float); aarch64-unknown-none needs nothing here.
let rustflags =
      λ(ctx : Ctx) ->
        append Text ["-C", "panic=abort"]
          (if arch ctx == "x86_64"
           then ["-C", "target-feature=+sse,+sse2,-soft-float"]
           else [] : List Text)
-- keep x18 out of Rust's live state like clang's -ffixed-x18; only nightly
-- honours that, so this is the kernel legs' flag (they already select nightly)
let nightlyRustflags =
      λ(ctx : Ctx) ->
        if arch ctx == "arm64"
        then append Text (rustflags ctx) ["-Zfixed-x18"]
        else rustflags ctx
let RustTC = { cargo : Text, rustc : Text, target : Text }
let rustOf =
      λ(ctx : Ctx) ->
        Optional/fold RustTC ctx.tc.Rust RustTC (λ(r : RustTC) -> r)
          { cargo = "cargo", rustc = "rustc", target = "" }
let rustTarget = λ(ctx : Ctx) -> (rustOf ctx).target
let cargo = λ(ctx : Ctx) -> (rustOf ctx).cargo
let obj =
      -- compile `srcRepo` (repo-relative) into `objRel` with a header depfile
      λ(ctx : Ctx) ->
        λ(compiler : Text) ->
          λ(flags : List Text) ->
            λ(deps : List Dep) ->
              λ(srcRepo : Text) ->
                λ(objRel : Text) ->
                  λ(compileFile : Optional Text) ->
                    duild.targetDefaults //
                      { name = objRel
                      , deps = deps
                      , inputs = [srcRepo]
                      , outputs = [objRel]
                      , cmd =
                        [ duild.step compiler
                            (append Text flags
                              ["-c", src ctx srcRepo, "-o", objRel])
                        ]
                      , depfile = Some (depOf objRel)
                      , restat = True
                      , compileFile = compileFile
                      }
let cxxObj =
      -- a C++ object compiled with the kernel flags
      λ(ctx : Ctx) ->
        λ(shared : Shared) ->
          λ(srcRepo : Text) ->
            λ(objRel : Text) ->
              obj ctx (cxx ctx) (kernelFlags ctx)
                [ dep shared.configDef
                , dep shared.wasmHeader
                , dep shared.fsHeader
                ] srcRepo objRel (Some (src ctx srcRepo))
let ccObj =
      λ(ctx : Ctx) ->
        λ(shared : Shared) ->
          λ(srcRepo : Text) ->
            let rel = Text/replace "kernel/" "" srcRepo
            let objRel = "obj/" ++ Text/replace ".cc" ".o" rel
            in cxxObj ctx shared srcRepo objRel
let asmObj =
      λ(ctx : Ctx) ->
        λ(shared : Shared) ->
          λ(srcRepo : Text) ->
            let rel = Text/replace "kernel/" "" srcRepo
            let objRel = "obj/" ++ Text/replace ".S" ".o" rel
            in obj ctx (cc ctx) (append Text ctx.cfg.archflags ["-MMD", "-MP"])
                 [dep shared.configDef] srcRepo objRel (None Text)
let sharedObj =
      λ(ctx : Ctx) ->
        λ(shared : Shared) ->
          λ(n : Text) ->
            cxxObj ctx shared ("lib/moosk/" ++ n ++ ".cc")
              ("obj/shared/" ++ n ++ ".o")
let generated =
      λ(ctx : Ctx) ->
        λ(generator : Text) ->
          λ(out : Text) ->
            let variantFile = ctx.variantFile
            in duild.targetDefaults //
                 { name = out
                 , inputs = [duildBin]
                 , outputs = [out]
                 , depfile = Some (out ++ ".d")
                 -- `duild text` writes the import list as the depfile
                 , cmd =
                   [ sh
                       (duildCmd ctx ++ " --root " ++ ctx.root ++ " text " ++
                         generator ++ " '(./" ++ variantFile ++
                         ").config' --depfile " ++ out ++ ".d > " ++ out)
                   ]
                 }
let cbindgenHeader =
      λ(ctx : Ctx) ->
        λ(dir : Text) ->
          λ(crate : Text) ->
            λ(srcs : List Text) ->
              λ(out : Text) ->
                duild.targetDefaults //
                  { name = out
                  , inputs = srcs
                  , outputs = [out]
                  , cmd =
                    [ sh
                        ("cbindgen " ++ src ctx dir ++ " --config " ++
                          src ctx (dir ++ "/cbindgen.toml") ++ " --crate " ++ crate ++
                          " --output " ++ out ++ ".raw" ++
                          " && sed -e '/#include <stdarg.h>/d' -e '/#include <stdlib.h>/d'" ++
                          " -e 's|^#include <stdint.h>|#include <stdint.h>\\n#ifdef __cplusplus\\nextern \"C\" {\\n#endif|' " ++
                          out ++ ".raw > " ++ out ++
                          " && printf '#ifdef __cplusplus\\n}\\n#endif\\n' >> " ++ out ++
                          " && rm " ++ out ++ ".raw")
                    ]
                  }
let cargoTarget =
      λ(c : duild.Cargo) ->
        λ(name : Text) ->
          λ(inputs : List Text) ->
            λ(out : Text) ->
              λ(rel : Text) ->
                let artifact = duild.cargoArtifact c rel
                in duild.targetDefaults //
                     { name = name
                     , inputs = inputs
                     , outputs = [out]
                     , env = duild.cargoEnv c
                     , cmd =
                       if artifact == out
                       then [duild.cargoStep c]
                       else [duild.cargoStep c, duild.step "cp" [artifact, out]]
                     }
let limitsEnv =
      -- `limits` knobs the Rust crates read, as MOOSK_CFG_<GROUP>_<NAME> env
      λ(ctx : Ctx) ->
        [ { mapKey = "MOOSK_CFG_NET_ARP_CACHE"
          , mapValue = Natural/show ctx.cfg.limits.net.arp_cache
          }
        ]
let kernelCargo =
      λ(ctx : Ctx) ->
        λ(dir : Text) ->
          λ(targetDir : Text) ->
            -- -Zbuild-std so the precompiled rlibs' x18 use is rebuilt away
            let arm64 = arch ctx == "arm64"
            in duild.cargoDefaults //
                 { exe = cargo ctx
                 , dir = src ctx dir
                 , targetDir = targetDir
                 , profile = <Debug | Release>.Release
                 , features = ["kernel"]
                 , noDefaultFeatures = True
                 , triple = Some (rustTarget ctx)
                 , rustflags =
                   if arm64 then nightlyRustflags ctx else rustflags ctx
                 , zflags =
                   if arm64
                   then [ "-Zbuild-std=core,alloc,compiler_builtins,panic_abort"
                        , "-Zbuild-std-features=compiler-builtins-mem"
                        ]
                   else [] : List Text
                 , extraEnv =
                   append { mapKey : Text, mapValue : Text } (limitsEnv ctx)
                     (if arm64
                     then [ { mapKey = "RUSTUP_TOOLCHAIN"
                            , mapValue = "nightly"
                            }
                          ]
                     else [] : List { mapKey : Text, mapValue : Text })
                 }
let hostCargo =
      λ(ctx : Ctx) ->
        λ(dir : Text) ->
          λ(targetDir : Text) ->
            duild.cargoDefaults //
              { exe = cargo ctx, dir = src ctx dir, targetDir = targetDir }
let globAll =
      λ(globs : List Text) ->
        List/fold Text globs (List Text)
          (λ(g : Text) -> λ(r : List Text) -> append Text (duild.glob g) r)
          ([] : List Text)
let crateSrcs =
      λ(dir : Text) ->
        λ(globs : List Text) ->
          append Text (globAll globs)
            [ dir ++ "/Cargo.toml", dir ++ "/Cargo.lock" ]
let defaults = duild.targetDefaults
let glob = duild.glob
let exists = duild/fs/exists
let phony =
      λ(name : Text) ->
        λ(deps : List Dep) -> duild.targetDefaults // { name = name, deps = deps }
in { Ctx = Ctx
   , up = up
   , src = src
   , Shared = Shared
   , sh = sh
   , shIn = shIn
   , step = step
   , stepIn = stepIn
   , append = append
   , map = map
   , join = join
   , filterOn = filterOn
   , glob = glob
   , exists = exists
   , defaults = defaults
   , Target = Target
   , Step = Step
   , Dep = Dep
   , dep = dep
   , cc = cc
   , cxx = cxx
   , ld = ld
   , ar = ar
   , llvmPrefix = llvmPrefix
   , llvmPrefixTool = llvmPrefixTool
   , llvmTool = llvmTool
   , llvmBuildBin = llvmBuildBin
   , objcopy = objcopy
   , hostCxx = hostCxx
   , dtc = dtc
   , duildBin = duildBin
   , duildCmd = duildCmd
   , arch = arch
   , qemuBinary = qemuBinary
   , substBuild = substBuild
   , qemuFlags = qemuFlags
   , shareFlags = shareFlags
   , dropFlag = dropFlag
   , kernelFlags = kernelFlags
   , libFlags = libFlags
   , userFlags = userFlags
   , rustflags = rustflags
   , nightlyRustflags = nightlyRustflags
   , rustTarget = rustTarget
   , cargo = cargo
   , obj = obj
   , cxxObj = cxxObj
   , ccObj = ccObj
   , asmObj = asmObj
   , sharedObj = sharedObj
   , generated = generated
   , cbindgenHeader = cbindgenHeader
   , cargoTarget = cargoTarget
   , kernelCargo = kernelCargo
   , hostCargo = hostCargo
   , globAll = globAll
   , crateSrcs = crateSrcs
   , phony = phony
   }
