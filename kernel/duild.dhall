-- kernel/duild.dhall — the kernel's part of the moosk build graph: one edge
-- per source, the link, the flat image on x86_64, and the `kernel` phony.
-- The shared helpers and the Ctx type live in configs/moosk/ctx.dhall.
let C = ../configs/moosk/ctx.dhall
let Target = C.Target
let Dep = C.Dep
let append = C.append
let map = C.map
in
   λ(ctx : C.Ctx) ->
     λ(shared : C.Shared) ->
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
             , { on = d.net, src = "drivers/virtio/vnet.cc" }
             ]
       -- kernel/net.cc is gated by the same flag via a #if in the file
       let srcExtra =
             List/fold { on : Bool, src : Text } driverSrcs (List Text)
               (λ(e : { on : Bool, src : Text }) ->
                 λ(r : List Text) ->
                   append Text (if e.on then [e.src] else [] : List Text) r)
               ([] : List Text)
       let ccSrcs =
             append Text (C.glob "kernel/*.cc")
               (append Text ["kernel/fs/fs.cc", "kernel/fs/tmpfs.cc", "kernel/fs/pipe.cc"]
                 (append Text (C.glob ("kernel/arch/" ++ arch ++ "/*.cc"))
                   (map Text Text (\s : Text -> "kernel/" ++ s) srcExtra)))
       let asmSrcs = C.glob ("kernel/arch/" ++ arch ++ "/*.S")
       let sharedNames = ["alloc", "printf", "string", "new"]
       -- QuickJS (deps/quickjs) glue: vendored core C files + our shim/glue.
       -- x86_64 is excluded: the kernel builds -mno-sse -msoft-float there and
       -- quickjs needs SSE regs for double returns (moos-quickjs.md).
       -- In a git worktree the submodule content sits one level deeper
       -- (deps/quickjs/quickjs), so probe which spelling exists.
       let qjsDir =
             if C.exists "deps/quickjs/quickjs.c"
             then "deps/quickjs"
             else "deps/quickjs/quickjs"
       let qjsOn = arch != "x86_64"
       let qjsCore = ["quickjs", "libregexp", "libunicode", "dtoa"]
       let qjsCFlags =
             append Text ctx.cfg.archflags
               [ "-Os"
               , "-ffreestanding"
               , "-fno-builtin"
               , "-fno-stack-protector"
               , "-fno-math-errno" -- sqrt/fabs/... must stay single FP insns
               , "-w" -- vendored code is not held to -Werror
               , "-DQUICKJS_NG_BUILD"
               , "-DNO_TM_GMTOFF"
               , "-Dalloca(n)=__builtin_alloca(n)"
               , "-I" ++ C.src ctx "kernel/quickjs/libc-shim"
               , "-I" ++ C.src ctx qjsDir
               , "-MMD"
               , "-MP"
               ]
       let qjsObjs =
             if qjsOn
             then
               map Text Target
                 (\f : Text ->
                   C.obj ctx (C.cc ctx) qjsCFlags ([] : List Dep)
                     (qjsDir ++ "/" ++ f ++ ".c")
                     ("obj/qjs/" ++ f ++ ".o")
                     (Some (C.src ctx (qjsDir ++ "/" ++ f ++ ".c"))))
                 qjsCore
             else [] : List Target
       let qjsGlueFlags =
             append Text (C.kernelFlags ctx)
               [ "-fno-math-errno"
               , "-I" ++ C.src ctx qjsDir
               , "-I" ++ C.src ctx "kernel/quickjs/libc-shim"
               ]
       let qjsGlueObjs =
             if qjsOn
             then
               map Text Target
                 (\s : Text ->
                   C.obj ctx (C.cxx ctx) qjsGlueFlags [C.dep shared.configDef]
                     s
                     ("obj/quickjs-glue/" ++
                        Text/replace ".cc" ".o"
                          (Text/replace "kernel/quickjs/" "" s))
                     (Some (C.src ctx s)))
                 (C.glob "kernel/quickjs/*.cc")
             else [] : List Target
       -- kernel/net.cc drives the Rust net stack (lib/net) through netrs.h, so
       -- its object additionally depends on the cbindgen header target
       let netRs = ../lib/net/duild.dhall ctx
       let netObj =
             C.obj ctx (C.cxx ctx) (C.kernelFlags ctx)
               [ C.dep shared.configDef
               , C.dep shared.wasmHeader
               , C.dep shared.fsHeader
               , C.dep netRs.header
               ]
               "kernel/net.cc" "obj/net.o" (Some (C.src ctx "kernel/net.cc"))
       let ccSrcsNoNet = C.filterOn ccSrcs (\s : Text -> s != "kernel/net.cc")
       let kObjs =
             C.append Target (map Text Target (C.ccObj ctx shared) ccSrcsNoNet) [netObj]
       let aObjs = map Text Target (C.asmObj ctx shared) asmSrcs
       let sObjs = map Text Target (C.sharedObj ctx shared) sharedNames
       -- asm objects go last: hand-written `adr` (arm64 trap_entry.S ->
       -- panic_stack in .bss) only reaches +-1 MiB, so .text must stay small
       -- AFTER the last asm object — the ~1 MiB of quickjs text and the Rust
       -- staticlibs (wasm/fs/net) all go before
       let cObjs =
             append Target kObjs
               (append Target qjsObjs (append Target qjsGlueObjs sObjs))
       let objs = append Target cObjs aObjs
       let objRels =
             append Text (map Target Text (\t : Target -> t.name) cObjs)
               (map Target Text (\t : Target -> t.name) aObjs)
       let netLibs =
             if d.net
             then { deps = [C.dep netRs.staticlib], libs = ["net-kernel/libmoos_net.a"] }
             else { deps = [] : List Dep, libs = [] : List Text }
       -- link order: c objects, Rust staticlibs, asm objects last
       let linkRels =
             C.append Text (map Target Text (\t : Target -> t.name) cObjs)
               (C.append Text netLibs.libs
                 (C.append Text
                   [ "wasm-kernel/libmoos_wasm.a", "fs-kernel/libmoos_fs.a" ]
                   (map Target Text (\t : Target -> t.name) aObjs)))
       let link =
             C.defaults //
               { name = "moosk"
               , deps =
                 append Dep (map Target Dep C.dep objs)
                   (append Dep
                     [C.dep shared.wasmLib, C.dep shared.fsLib] netLibs.deps)
               , inputs = ["kernel/arch/" ++ arch ++ "/linker.ld"]
               , outputs = ["moosk"]
               , cmd =
                 [ C.step (C.ld ctx)
                     (C.append Text ctx.cfg.ldarchflags
                       (C.append Text
                         [ "-T" ++
                             C.src ctx ("kernel/arch/" ++ arch ++ "/linker.ld")
                         , "-o"
                         , "moosk"
                         ]
                         linkRels))
                 ]
               }
       let flatImage : List Target =
             if arch == "x86_64"
             then ([ C.defaults //
                       { name = "moosk.bin"
                       , deps = [C.dep link]
                       , outputs = ["moosk.bin"]
                       , cmd =
                         [ C.step (C.objcopy ctx)
                             ["-O", "binary", "moosk", "moosk.bin"]
                         ]
                       }
                   ] : List Target)
             else [] : List Target
       let kernelPhony =
             C.phony "kernel"
               (append Dep [C.dep link] (map Target Dep C.dep flatImage))
       in
          { targets =
            append Target netRs.targets
              (append Target objs
                (append Target [link] (append Target flatImage [kernelPhony])))
          , kernel = kernelPhony
          }
