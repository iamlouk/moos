-- host/duild.dhall — the moos(k) host runner crate: the `moos-host` CLI,
-- a host tool like the wasm/ and lib/fs/ CLIs (variant-independent, shared
-- by every variant's graph, CARGO_TARGET_DIR = build/host/host). The guest
-- engine is a path dependency on wasm/, so its sources are inputs here too.
let C = ../configs/moosk/ctx.dhall
let duild = ../utils/duild/duild.dhall
in
   λ(ctx : C.Ctx) ->
     let inputs =
           C.append Text
             (C.globAll
               [ "host/*.rs"
               , "host/Cargo.toml"
               , "host/Cargo.lock"
               , "wasm/*.rs"
               , "wasm/arch/*.rs"
               , "wasm/Cargo.toml"
               , "wasm/Cargo.lock"
               ])
             ([] : List Text)
     let host = C.hostCargo ctx "host" "../host/host"
     let cli =
           C.cargoTarget host (duild.cargoArtifact host "moos-host") inputs
             (duild.cargoArtifact host "moos-host") "moos-host"
     in
        { targets = [cli], cli = cli }
