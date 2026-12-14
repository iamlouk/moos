-- lib/moos-rs/duild.dhall — the Rust user-space crate (moos-rs): the hello-rs
-- example user ELF, cross-compiled per variant and hardlinked into the 9p
-- share like the C++ user apps. cargo links the bin directly (rust-lld +
-- user/user.ld via RUSTFLAGS; rustc runs with cwd = the crate dir, so the -T
-- path is relative to lib/moos-rs), then the artifact is copied to
-- user/hello-rs.elf.
let C = ../../configs/moosk/ctx.dhall
let duild = ../../utils/duild/duild.dhall
in
   λ(ctx : C.Ctx) ->
     let inputs =
           C.append Text (C.globAll ["lib/moos-rs/*.rs"])
             ["lib/moos-rs/Cargo.toml", "lib/moos-rs/Cargo.lock"]
     let userCargo =
           duild.cargoDefaults //
             { exe = C.cargo ctx
             , dir = C.src ctx "lib/moos-rs"
             , targetDir = "moos-rs-user"
             , profile = <Debug | Release>.Release
             , features = ["user"]
             , noDefaultFeatures = True
             , triple = Some (C.rustTarget ctx)
             , rustflags =
               C.append Text (C.rustflags ctx)
                 [ "-C"
                 , "relocation-model=static"
                 , "-C"
                 , "link-arg=-T../../user/user.ld"
                 ]
             }
     let elf =
           C.cargoTarget userCargo "moos-rs-user/hello-rs" inputs
             "user/hello-rs.elf" "hello-rs"
     let arch = C.arch ctx
     let link =
           let dest = C.src ctx ("tests/fixture/bin/" ++ arch ++ "/hello-rs")
           in
              C.defaults //
                { name = dest
                , deps = [C.dep elf]
                , outputs = [dest]
                , cmd =
                  [ C.step "mkdir"
                      ["-p", C.src ctx ("tests/fixture/bin/" ++ arch)]
                  , C.step "ln" ["-f", "user/hello-rs.elf", dest]
                  ]
                }
     in { targets = [elf, link], userApp = link }
