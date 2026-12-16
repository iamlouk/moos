-- duild.dhall — entry point: a variant file imports it and calls `mkBuild`,
-- which composes the per-directory graphs (each owns its sources) with the
-- generated files and the top-level phonies. Deps are `Target` values, so a
-- typo is a type error rather than a dangling name.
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
                  -- x86 has no DT interrupt controller to resolve `interrupts`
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
        let libmoosk = ./lib/moosk/duild.dhall ctx
        let hostRunner = ./host/duild.dhall ctx
        let shared =
              { configDef = configDef
              , wasmHeader = wasm.header
              , fsHeader = fs.header
              , wasmLib = wasm.staticlib
              , fsLib = fs.staticlib
              , libmoosk = libmoosk.archive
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
                       (append Target hostRunner.targets
                         (append Target libmoosk.targets
                           (append Target run.targets tools.targets)))))))
           , default = ["all"]
           }
in { MooskVariant = MooskVariant, Args = Args, mkBuild = mkBuild }
