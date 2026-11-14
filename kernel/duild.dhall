-- kernel/duild.dhall — the kernel's part of the moosk build graph: one edge
-- per source, the link, the flat image on x86_64, and the `kernel` phony.
-- The shared helpers and the Ctx type live in configs/moosk/ctx.dhall.
let C = ../configs/moosk/ctx.dhall

let Target = C.Target

let Dep = C.Dep

let append = C.append

let map = C.map

in  λ(ctx : C.Ctx) →
    λ(shared : C.Shared) →
      let arch = C.arch ctx

      let d = ctx.cfg.drivers

      let driverSrcs =
            [ { on = d.uart_ns16550a
              , src = "drivers/uart/ns16550a/ns16550a.cc"
              }
            , { on = d.uart_ns16550a_pio
              , src = "drivers/uart/ns16550a_pio/ns16550a_pio.cc"
              }
            , { on = d.uart_pl011, src = "drivers/uart/pl011/pl011.cc" }
            , { on = d.virtio, src = "drivers/virtio/virtio.cc" }
            , { on = d.virtio_mmio, src = "drivers/virtio/virtio_mmio.cc" }
            , { on = d.virtio_pci, src = "drivers/virtio/virtio_pci.cc" }
            , { on = d.vserial, src = "drivers/virtio/vserial.cc" }
            , { on = d.vrng, src = "drivers/virtio/vrng.cc" }
            , { on = d.p9, src = "fs/9p/9p.cc" }
            , { on = d.block, src = "drivers/block/block.cc" }
            , { on = d.virtio_blk, src = "drivers/virtio/vblk.cc" }
            , { on = d.rust_fs, src = "fs/rust.cc" }
            , { on = d.gpu, src = "drivers/virtio/vgpu.cc" }
            , { on = d.gpu, src = "drivers/display/bochs-display.cc" }
            , { on = d.kbd, src = "drivers/virtio/vkbd.cc" }
            ]

      let srcExtra =
            List/fold
              { on : Bool, src : Text }
              driverSrcs
              (List Text)
              ( λ(e : { on : Bool, src : Text }) →
                λ(r : List Text) →
                  append Text (if e.on then [ e.src ] else [] : List Text) r
              )
              ([] : List Text)

      let ccSrcs =
            append
              Text
              (C.glob "kernel/*.cc")
              ( append
                  Text
                  [ "kernel/fs/fs.cc" ]
                  ( append
                      Text
                      (C.glob ("kernel/arch/" ++ arch ++ "/*.cc"))
                      (map Text Text (λ(s : Text) → "kernel/" ++ s) srcExtra)
                  )
              )

      let asmSrcs = C.glob ("kernel/arch/" ++ arch ++ "/*.S")

      let sharedNames = [ "alloc", "printf", "string", "new" ]

      let kObjs = map Text Target (C.ccObj ctx shared) ccSrcs

      let aObjs = map Text Target (C.asmObj ctx shared) asmSrcs

      let sObjs = map Text Target (C.sharedObj ctx shared) sharedNames

      let objs = append Target kObjs (append Target aObjs sObjs)

      let objRels = map Target Text (λ(t : Target) → t.name) objs

      let link =
              C.defaults
            ⫽ { name = "moosk"
              , deps =
                  append
                    Dep
                    (map Target Dep C.dep objs)
                    [ C.dep shared.wasmLib, C.dep shared.fsLib ]
              , inputs = [ "kernel/arch/" ++ arch ++ "/linker.ld" ]
              , outputs = [ "moosk" ]
              , cmd =
                [ C.step
                    (C.ld ctx)
                    ( C.append
                        Text
                        ctx.cfg.ldarchflags
                        ( C.append
                            Text
                            [     "-T"
                              ++  C.src
                                    ctx
                                    ("kernel/arch/" ++ arch ++ "/linker.ld")
                            , "-o"
                            , "moosk"
                            ]
                            ( C.append
                                Text
                                objRels
                                [ "wasm-kernel/libmoos_wasm.a"
                                , "fs-kernel/libmoos_fs.a"
                                ]
                            )
                        )
                    )
                ]
              }

      let flatImage
          : List Target
          = if    arch == "x86_64"
            then    [   C.defaults
                      ⫽ { name = "moosk.bin"
                        , deps = [ C.dep link ]
                        , outputs = [ "moosk.bin" ]
                        , cmd =
                          [ C.step
                              (C.objcopy ctx)
                              [ "-O", "binary", "moosk", "moosk.bin" ]
                          ]
                        }
                    ]
                  : List Target
            else  [] : List Target

      let kernelPhony =
            C.phony
              "kernel"
              (append Dep [ C.dep link ] (map Target Dep C.dep flatImage))

      in  { targets =
              append
                Target
                objs
                ( append
                    Target
                    [ link ]
                    (append Target flatImage [ kernelPhony ])
                )
          , kernel = kernelPhony
          }
