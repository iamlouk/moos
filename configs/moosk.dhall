-- configs/moosk.dhall — moosk-specific duild build-graph library.
-- Project-agnostic schemas live in utils/duild/*.dhall; this file turns a
-- moosk target config (configs/schema.dhall) + toolchains into the duild
-- Build graph (one ninja edge per file).
--
-- The graph itself is owned by the directory that owns the sources: kernel/,
-- lib/moosk/, user/, wasm/ and lib/fs/ each have a duild.dhall that takes the
-- shared Ctx (configs/moosk/ctx.dhall) and returns its targets. This file only
-- builds the Ctx, folds those lists together, and adds the generated files and
-- the top-level phonies.
--
-- Path convention: ninja runs every recipe with cwd = build/<id>/, so recipes
-- spell repo files as `../../<repo-relative>` and build outputs bare. Nothing
-- in build.ninja is absolute, so the checkout can be moved and the build still
-- works. This is also what makes the build incremental: clang's -MMD depfile
-- names its target exactly as `-o` spelled it, and ninja discards a depfile
-- whose target does not match the edge output.

let duild = ../utils/duild/duild.dhall
let tcLib = ../utils/duild/toolchains.dhall
let Schema = ./schema.dhall
let C = ./moosk/ctx.dhall

let Target = duild.Target
let append = C.append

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
      }

-- Build the full moosk target graph for one variant
let mkBuild : Args -> duild.Build =
      λ(a : Args) →
        let ctx = { id = a.id, cfg = a.cfg, tc = a.tc, root = C.up } : C.Ctx

        -- dhall-generated files: the generator is a dhall function over the
        -- target config, which lives inside the variant file (so the
        -- evaluation needs duild's builtins, not plain dhallx)
        let configDef = C.generated ctx "configs/def.dhall" "config.def"
        let dts = C.generated ctx "configs/dts.dhall" "moos.dts"
        let dtb =
              C.defaults //
                { name = "moos.dtb"
                , deps = [ "moos.dts" ]
                , outputs = [ "moos.dtb" ]
                , cmd =
                    [ duild.step (C.dtc ctx)
                        [ "-I", "dts", "-O", "dtb", "-o", "moos.dtb", "moos.dts" ]
                    ]
                }

        -- every directory that owns sources contributes its own targets
        let dirs =
              [ ../kernel/duild.dhall
              , ../lib/moosk/duild.dhall
              , ../user/duild.dhall
              , ../wasm/duild.dhall
              , ../lib/fs/duild.dhall
              , ./moosk/run.dhall
              ]
        let dirTargets =
              List/fold (C.Ctx -> { targets : List Target }) dirs (List Target)
                (λ(f : C.Ctx -> { targets : List Target }) → λ(r : List Target) →
                    append Target (f ctx).targets r
                )
                ([] : List Target)

        let dtbPhony = C.phony "dtb" [ "moos.dtb" ]
        let all = C.phony "all" [ "kernel", "dtb", "user" ]

        in  { rootEnv = tcLib.toEnv a.tc
            , targets =
                append Target [ configDef, dts, dtb ]
                  (append Target dirTargets [ dtbPhony, all ])
            , default = [ "all" ]
            }

in  { MooskVariant, Args, mkBuild }
