-- duild.dhall — the moosk build graph. This is the entry point: a variant
-- file (configs/variants/<id>.dhall) imports it and calls `mkBuild`.
-- Project-agnostic schemas live in utils/duild/*.dhall; this file turns a
-- moosk target config (configs/schema.dhall) + toolchains into the duild
-- Build graph (one ninja edge per file).
--
-- The graph itself is owned by the directory that owns the sources: kernel/,
-- lib/moosk/, user/, wasm/ and lib/fs/ each have a duild.dhall that takes the
-- shared Ctx (configs/moosk/ctx.dhall) and returns its targets. This file
-- composes them in dependency order and adds the generated files and the
-- top-level phonies.
--
-- The composition is explicit rather than a fold over a list of files: a
-- dependency edge is a `duild.Dep`, which can only be built from a Target
-- value (`duild.dep`), so the producer has to be in scope where the consumer
-- is written. That is what makes a typo in a dep a type error instead of a
-- dangling name. `Shared` carries the targets more than one directory needs.
--
-- Path convention: ninja runs every recipe with cwd = build/<id>/, so recipes
-- spell repo files as `../../<repo-relative>` and build outputs bare. Nothing
-- in build.ninja is absolute, so the checkout can be moved and the build still
-- works. This is also what makes the build incremental: clang's -MMD depfile
-- names its target exactly as `-o` spelled it, and ninja discards a depfile
-- whose target does not match the edge output.
let duild = ./utils/duild/duild.dhall
let tcLib = ./utils/duild/toolchains.dhall
let Schema = ./configs/schema.dhall
let C = ./configs/moosk/ctx.dhall
let Target = duild.Target
let append = C.append
let MooskVariant =
      { id : Text
      , config : Schema
      , toolchains : duild.Toolchains
      , build : duild.Build
      }
let Args =
      { id : Text, cfg : Schema, tc : duild.Toolchains, variant : Text }
let mkBuild : Args -> duild.Build =
      λ(a : Args) ->
        let ctx =
              ({ id = a.id
               , cfg = a.cfg
               , tc = a.tc
               , root = C.up
               , variantFile = a.variant
               } : C.Ctx)
        let configDef = C.generated ctx "configs/def.dhall" "config.def"
        let dts = C.generated ctx "configs/dts.dhall" "moos.dts"
        let dtbFile =
              C.defaults //
                { name = "moos.dtb"
                , deps = [C.dep dts]
                , outputs = ["moos.dtb"]
                , cmd =
                  -- x86 has no DT interrupt controller (the APIC is
                  -- programmed directly), so its uart's `interrupts` property
                  -- has no interrupt-parent to resolve to — silence just
                  -- that check for x86_64.
                  [ C.step (C.dtc ctx)
                      (append Text
                        (if C.arch ctx == "x86_64"
                          then ["-Wno-interrupts_property"]
                          else [] : List Text)
                        ["-I", "dts", "-O", "dtb", "-o", "moos.dtb", "moos.dts"])
                  ]
                }
        let dtb = C.phony "dtb" [C.dep dtbFile]
        let wasm = ./wasm/duild.dhall ctx
        let fs = ./lib/fs/duild.dhall ctx
        let moosRs = ./lib/moos-rs/duild.dhall ctx
        let libmoosk = ./lib/moosk/duild.dhall ctx
        let hostRunner = ./host/duild.dhall ctx
        let shared =
              { configDef = configDef
              , wasmHeader = wasm.header
              , fsHeader = fs.header
              , wasmLib = wasm.staticlib
              , fsLib = fs.staticlib
              , libmoosk = libmoosk.archive
              , rustUser = moosRs.userApp
              }
        let kernel = ./kernel/duild.dhall ctx shared
        let user = ./user/duild.dhall ctx shared
        let run =
              ./configs/moosk/run.dhall ctx
                { kernel = kernel.kernel, dtb = dtb, user = user.user }
        let all = C.phony "all" [C.dep kernel.kernel, C.dep dtb, C.dep user.user]
        let host =
              C.phony "host"
                [ C.dep wasm.cli
                , C.dep fs.cli
                , C.dep hostRunner.cli
                ]
        let tools =
              ./configs/moosk/tools.dhall ctx
                { all = C.dep all
                , kernel = C.dep kernel.kernel
                , user = C.dep user.user
                , wasmCli = C.dep wasm.cli
                , fsCli = C.dep fs.cli
                , hostCli = C.dep hostRunner.cli
                }
        in
           { rootEnv = tcLib.toEnv a.tc
           , targets =
             append Target [configDef, dts, dtbFile, dtb, all, host]
               (append Target kernel.targets
                 (append Target user.targets
                   (append Target wasm.targets
                     (append Target fs.targets
                       (append Target moosRs.targets
                         (append Target hostRunner.targets
                           (append Target libmoosk.targets
                             (append Target run.targets tools.targets))))))))
           , default = ["all"]
           }
in { MooskVariant = MooskVariant, Args = Args, mkBuild = mkBuild }
