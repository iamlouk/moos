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
             , { on = d.uart_host_console
               , src = "arch/host/host-console.cc"
               }
             , { on = d.hostfs, src = "arch/host/hostfs.cc" }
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
       let srcExtra =
             -- kernel/net.cc is gated by the same flag via a #if in the file
             List/fold { on : Bool, src : Text } driverSrcs (List Text)
               (λ(e : { on : Bool, src : Text }) ->
                 λ(r : List Text) ->
                   append Text (if e.on then [e.src] else [] : List Text) r)
               ([] : List Text)
       let ccSrcs =
             append Text (C.glob "kernel/*.cc")
               (append Text
                 ["kernel/fs/fs.cc", "kernel/fs/tmpfs.cc", "kernel/fs/pipe.cc"]
                 (append Text (C.glob ("kernel/arch/" ++ arch ++ "/*.cc"))
                   (map Text Text (\s : Text -> "kernel/" ++ s) srcExtra)))
       let asmSrcs = C.glob ("kernel/arch/" ++ arch ++ "/*.S")
       let sharedNames = ["alloc", "printf", "string", "new"]
       let qjsDir =
             -- QuickJS (deps/quickjs) glue: vendored core C files + our shim/glue.
             -- x86_64 is excluded: the kernel builds -mno-sse -msoft-float there and
             -- quickjs needs SSE regs for double returns (moos-quickjs.md).
             -- In a git worktree the submodule content sits one level deeper
             -- (deps/quickjs/quickjs), so probe which spelling exists.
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
               , -- sqrt/fabs/... must stay single FP insns
                 "-fno-math-errno"
               , -- vendored code is not held to -Werror
                 "-w"
               , "-DQUICKJS_NG_BUILD"
               , "-DNO_TM_GMTOFF"
               , "-Dalloca(n)=__builtin_alloca(n)"
               , -- the shared C shim headers + the quickjs leg's config
                 "-I" ++ C.src ctx "kernel/c-shim/include"
               , "-I" ++ C.src ctx "kernel/c-shim/quickjs"
               , "-I" ++ C.src ctx qjsDir
               , "-MMD"
               , "-MP"
               ]
       let qjsObjs =
             if qjsOn
             then map Text Target
                    (λ(f : Text) ->
                      C.obj ctx (C.cc ctx) qjsCFlags ([] : List Dep)
                        (qjsDir ++ "/" ++ f ++ ".c") ("obj/qjs/" ++ f ++ ".o")
                        (Some (C.src ctx (qjsDir ++ "/" ++ f ++ ".c")))) qjsCore
             else [] : List Target
       let qjsGlueFlags =
             append Text (C.kernelFlags ctx)
               [ "-fno-math-errno"
               , "-I" ++ C.src ctx qjsDir
               , "-I" ++ C.src ctx "kernel/c-shim/include"
               , "-I" ++ C.src ctx "kernel/c-shim/quickjs"
               ]
       let cShimQjsSrcs =
             -- the shared C shim's quickjs leg: generic libc + libm (strong
             -- symbols; the sshd leg's copies are weak, see kernel/c-shim)
             ["kernel/c-shim/libc.cc", "kernel/c-shim/libm.cc"]
       let cShimQjsObjs =
             map Text Target
               (λ(s : Text) ->
                 C.obj ctx (C.cxx ctx) qjsGlueFlags [C.dep shared.configDef] s
                   ("obj/c-shim-qjs/" ++
                     Text/replace ".cc" ".o"
                       (Text/replace "kernel/c-shim/" "" s))
                   (Some (C.src ctx s))) cShimQjsSrcs
       let qjsGlueObjs =
             if qjsOn
             then C.append Target
                    (map Text Target
                      (λ(s : Text) ->
                        C.obj ctx (C.cxx ctx) qjsGlueFlags [C.dep shared.configDef]
                          s
                          ("obj/quickjs-glue/" ++
                            Text/replace ".cc" ".o"
                              (Text/replace "kernel/quickjs/" "" s))
                          (Some (C.src ctx s))) (C.glob "kernel/quickjs/*.cc"))
                    cShimQjsObjs
             else [] : List Target
       let netRs = ../lib/net/duild.dhall ctx
       let netObj =
             -- kernel/net.cc drives the Rust net stack (lib/net) through netrs.h, so
             -- its object additionally depends on the cbindgen header target
             C.obj ctx (C.cxx ctx) (C.kernelFlags ctx)
               [ C.dep shared.configDef
               , C.dep shared.wasmHeader
               , C.dep shared.fsHeader
               , C.dep netRs.header
               ] "kernel/net.cc" "obj/net.o" (Some (C.src ctx "kernel/net.cc"))
       let dbDir =
             -- sshd: the dropbear port (kernel/sshd/*). The vendored tree
             -- (deps/dropbear) is copied into the build dir, the moosk patch is
             -- applied and default_options_guard.h is generated, then the server
             -- file set + vendored crypto libs are compiled against the shared
             -- C shim headers in kernel/c-shim/include (+ the sshd leg config in
             -- kernel/c-shim/sshd). In a git worktree the submodule
             -- content may sit one level deeper — probe which spelling exists.
             if C.exists "deps/dropbear/src/svr-session.c"
             then "deps/dropbear"
             else "deps/dropbear/dropbear"
       let dbSrcs =
             -- upstream Makefile.in object lists minus client/main/pam/agent/x11
             [ "dbutil"
             , "buffer"
             , "dbhelpers"
             , "dss"
             , "bignum"
             , "signkey"
             , "rsa"
             , "dbrandom"
             , "queue"
             , "atomicio"
             , "compat"
             , "fake-rfc2553"
             , "ltc_prng"
             , "ecc"
             , "ecdsa"
             , "sk-ecdsa"
             , "crypto_desc"
             , "curve25519"
             , "ed25519"
             , "sk-ed25519"
             , "dbmalloc"
             , "gensignkey"
             , "gendss"
             , "genrsa"
             , "gened25519"
             , "common-session"
             , "packet"
             , "common-algo"
             , "common-kex"
             , "common-channel"
             , "common-chansession"
             , "termcodes"
             , "loginrec"
             , "tcp-accept"
             , "listener"
             , "process-packet"
             , "dh_groups"
             , "common-runopts"
             , "circbuffer"
             , "list"
             , "netio"
             , "chachapoly"
             , "gcm"
             , "kex-x25519"
             , "kex-dh"
             , "kex-ecdh"
             , "kex-pqhybrid"
             , "sntrup761"
             , "mlkem768"
             , "svr-kex"
             , "svr-auth"
             , "sshpty"
             , "svr-authpasswd"
             , "svr-authpubkey"
             , "svr-authpubkeyoptions"
             , "svr-session"
             , "svr-service"
             , "svr-chansession"
             , "svr-runopts"
             , "svr-tcpfwd"
             ]
       let dbPrepInputs =
             C.append Text
               (C.globAll
                 [ dbDir ++ "/src/*.c"
                 , dbDir ++ "/src/*.h"
                 , dbDir ++ "/libtomcrypt/src/*/*.c"
                 , dbDir ++ "/libtomcrypt/src/headers/*.h"
                 , dbDir ++ "/libtommath/*.c"
                 , dbDir ++ "/libtommath/*.h"
                 ]) ["kernel/sshd/dropbear-moosk.patch"]
       let dbPrep =
             C.defaults //
               { name = "dropbear-prep"
               , inputs = dbPrepInputs
               , outputs = ["dropbear/.prepared"]
               , cmd =
                 [ C.sh
                     ("rm -rf dropbear && mkdir -p dropbear && cp -r " ++
                       C.src ctx (dbDir ++ "/src") ++ " " ++
                       C.src ctx (dbDir ++ "/libtomcrypt") ++ " " ++
                       C.src ctx (dbDir ++ "/libtommath") ++ " dropbear/ && sh " ++
                       C.src ctx (dbDir ++ "/src/ifndef_wrapper.sh") ++
                       " < dropbear/src/default_options.h > dropbear/src/default_options_guard.h && patch -d dropbear -p1 < " ++
                       C.src ctx "kernel/sshd/dropbear-moosk.patch" ++
                       " && touch dropbear/.prepared")
                 ]
               }
       let dbCFlags =
             C.append Text ctx.cfg.archflags
               [ "-Os"
               , "-ffreestanding"
               , "-fno-builtin"
               , "-fno-stack-protector"
               , -- vendored code is not held to -Werror
                 "-w"
               , "-DLOCALOPTIONS_H_EXISTS"
               , -- use the vendored libtomcrypt/libtommath
                 "-DBUNDLED_LIBTOM"
               , "-I" ++ C.src ctx "kernel/c-shim/include"
               , "-I" ++ C.src ctx "kernel/c-shim/sshd"
               , "-I" ++ C.src ctx "kernel/sshd"
               , "-Idropbear/src"
               , "-Idropbear/libtomcrypt/src/headers"
               , "-Idropbear/libtommath"
               , "-MMD"
               , "-MP"
               ]
       let dbObj =
             -- one object from the patched build-dir copy: rel is relative to
             -- dropbear/ (build-dir), objRel the output
             λ(rel : Text) ->
               λ(objRel : Text) ->
                 C.defaults //
                   { name = objRel
                   , deps = [C.dep dbPrep]
                   , inputs = [] : List Text
                   , outputs = [objRel]
                   , cmd =
                     -- order-only: the source is the
                     -- patched build-dir copy, repo inputs live on dbPrep
                     [ C.step (C.cc ctx)
                         (C.append Text dbCFlags
                           ["-c", "dropbear/" ++ rel, "-o", objRel])
                     ]
                   , depfile = Some (Text/replace ".o" ".d" objRel)
                   , restat = True
                   }
       let dbRel = \p : Text -> "dropbear/" ++ Text/replace (dbDir ++ "/") "" p
       let dbSrcObjs =
             -- repo-relative glob path -> patched-copy-relative path
             map Text Target
               (λ(f : Text) ->
                 dbObj ("src/" ++ f ++ ".c") ("obj/sshd/db/" ++ f ++ ".o"))
               dbSrcs
       let ltcCFlags =
             C.append Text dbCFlags ["-DLTC_SOURCE", "-DUSE_LTM", "-DLTM_DESC"]
       let ltcObj =
             λ(p : Text) ->
               let rel = Text/replace (dbDir ++ "/") "" p
               in
                  C.defaults //
                    { name = "obj/sshd/ltc/" ++ rel ++ ".o"
                    , deps = [C.dep dbPrep]
                    , inputs = [] : List Text
                    , outputs = ["obj/sshd/ltc/" ++ rel ++ ".o"]
                    , cmd =
                      [ C.step (C.cc ctx)
                          (C.append Text ltcCFlags
                            [ "-c"
                            , "dropbear/" ++ rel
                            , "-o"
                            , "obj/sshd/ltc/" ++ rel ++ ".o"
                            ])
                      ]
                    , depfile = Some ("obj/sshd/ltc/" ++ rel ++ ".d")
                    , restat = True
                    }
       let ltcObjs =
             map Text Target ltcObj
               (C.filterOn
                 (C.globAll
                   [ dbDir ++ "/libtomcrypt/src/ciphers/*.c"
                   , dbDir ++ "/libtomcrypt/src/ciphers/aes/*.c"
                   , dbDir ++ "/libtomcrypt/src/ciphers/safer/*.c"
                   , dbDir ++ "/libtomcrypt/src/ciphers/twofish/*.c"
                   , dbDir ++ "/libtomcrypt/src/encauth/ccm/*.c"
                   , dbDir ++ "/libtomcrypt/src/encauth/chachapoly/*.c"
                   , dbDir ++ "/libtomcrypt/src/encauth/eax/*.c"
                   , dbDir ++ "/libtomcrypt/src/encauth/gcm/*.c"
                   , dbDir ++ "/libtomcrypt/src/encauth/ocb/*.c"
                   , dbDir ++ "/libtomcrypt/src/encauth/ocb3/*.c"
                   , dbDir ++ "/libtomcrypt/src/hashes/*.c"
                   , dbDir ++ "/libtomcrypt/src/hashes/chc/*.c"
                   , dbDir ++ "/libtomcrypt/src/hashes/helper/*.c"
                   , dbDir ++ "/libtomcrypt/src/hashes/sha2/*.c"
                   , dbDir ++ "/libtomcrypt/src/hashes/whirl/*.c"
                   , dbDir ++ "/libtomcrypt/src/mac/blake2/*.c"
                   , dbDir ++ "/libtomcrypt/src/mac/f9/*.c"
                   , dbDir ++ "/libtomcrypt/src/mac/hmac/*.c"
                   , dbDir ++ "/libtomcrypt/src/mac/omac/*.c"
                   , dbDir ++ "/libtomcrypt/src/mac/pelican/*.c"
                   , dbDir ++ "/libtomcrypt/src/mac/pmac/*.c"
                   , dbDir ++ "/libtomcrypt/src/mac/poly1305/*.c"
                   , dbDir ++ "/libtomcrypt/src/mac/xcbc/*.c"
                   , dbDir ++ "/libtomcrypt/src/math/*.c"
                   , dbDir ++ "/libtomcrypt/src/math/fp/*.c"
                   , dbDir ++ "/libtomcrypt/src/misc/*.c"
                   , dbDir ++ "/libtomcrypt/src/misc/base64/*.c"
                   , dbDir ++ "/libtomcrypt/src/misc/crypt/*.c"
                   , dbDir ++ "/libtomcrypt/src/misc/hkdf/*.c"
                   , dbDir ++ "/libtomcrypt/src/misc/pkcs5/*.c"
                   , dbDir ++ "/libtomcrypt/src/modes/cbc/*.c"
                   , dbDir ++ "/libtomcrypt/src/modes/cfb/*.c"
                   , dbDir ++ "/libtomcrypt/src/modes/ctr/*.c"
                   , dbDir ++ "/libtomcrypt/src/modes/ecb/*.c"
                   , dbDir ++ "/libtomcrypt/src/modes/f8/*.c"
                   , dbDir ++ "/libtomcrypt/src/modes/lrw/*.c"
                   , dbDir ++ "/libtomcrypt/src/modes/ofb/*.c"
                   , dbDir ++ "/libtomcrypt/src/modes/xts/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/asn1/der/bit/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/asn1/der/boolean/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/asn1/der/choice/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/asn1/der/generalizedtime/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/asn1/der/ia5/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/asn1/der/integer/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/asn1/der/object_identifier/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/asn1/der/octet/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/asn1/der/printable_string/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/asn1/der/sequence/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/asn1/der/set/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/asn1/der/short_integer/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/asn1/der/teletex_string/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/asn1/der/utctime/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/asn1/der/utf8/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/dh/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/dsa/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/ecc/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/katja/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/pkcs1/*.c"
                   , dbDir ++ "/libtomcrypt/src/pk/rsa/*.c"
                   , dbDir ++ "/libtomcrypt/src/prngs/*.c"
                   , dbDir ++ "/libtomcrypt/src/stream/chacha/*.c"
                   , dbDir ++ "/libtomcrypt/src/stream/rc4/*.c"
                   , dbDir ++ "/libtomcrypt/src/stream/sober128/*.c"
                   ]) (\p : Text -> Text/replace "/sober128tab.c" "" p == p))
       let ltmCFlags = C.append Text dbCFlags ["-Idropbear/libtommath"]
       let ltmObj =
             -- sober128tab.c is an unguarded table for a disabled prng
             -- libtommath: same flags as the dropbear sources + its own dir
             λ(p : Text) ->
               let f = Text/replace (dbDir ++ "/libtommath/") "" p
               in
                  C.defaults //
                    { name = "obj/sshd/ltm/" ++ f ++ ".o"
                    , deps = [C.dep dbPrep]
                    , inputs = [] : List Text
                    , outputs = ["obj/sshd/ltm/" ++ f ++ ".o"]
                    , cmd =
                      [ C.step (C.cc ctx)
                          (C.append Text ltmCFlags
                            [ "-c"
                            , "dropbear/libtommath/" ++ f
                            , "-o"
                            , "obj/sshd/ltm/" ++ f ++ ".o"
                            ])
                      ]
                    , depfile = Some ("obj/sshd/ltm/" ++ f ++ ".d")
                    , restat = True
                    }
       let ltmObjs = map Text Target ltmObj (C.glob (dbDir ++ "/libtommath/*.c"))
       let sshdGlueFlags =
             -- our glue: compiled with the kernel flags + the shared C shim
             -- headers + the sshd leg's per-dep config
             C.append Text (C.kernelFlags ctx)
               [ "-I" ++ C.src ctx "kernel/sshd"
               , "-I" ++ C.src ctx "kernel/c-shim/include"
               , "-I" ++ C.src ctx "kernel/c-shim/sshd"
               ]
       let cShimSshdObjs =
             -- the shared C shim's sshd leg: generic libc (weak duplicates of
             -- the quickjs leg's strong set) + the POSIX/fd layer
             map Text Target
               (λ(s : Text) ->
                 C.obj ctx (C.cxx ctx) sshdGlueFlags
                   [C.dep shared.configDef, C.dep netRs.header] s
                   ("obj/c-shim-sshd/" ++
                     Text/replace ".cc" ".o"
                       (Text/replace "kernel/c-shim/" "" s))
                   (Some (C.src ctx s)))
               ["kernel/c-shim/libc.cc", "kernel/c-shim/posix.cc"]
       let sshdObj =
             C.obj ctx (C.cxx ctx) (C.kernelFlags ctx)
               [ C.dep shared.configDef
               , C.dep shared.wasmHeader
               , C.dep shared.fsHeader
               , C.dep netRs.header
               ] "kernel/sshd/sshd.cc" "obj/sshd.o"
               (Some (C.src ctx "kernel/sshd/sshd.cc"))
       let sshdObjs =
             if d.net
             then C.append Target (C.append Target cShimSshdObjs [sshdObj])
                    (C.append Target dbSrcObjs (C.append Target ltcObjs ltmObjs))
             else [] : List Target
       let ccSrcsNoNet = C.filterOn ccSrcs (\s : Text -> s != "kernel/net.cc")
       let kObjs =
             C.append Target (map Text Target (C.ccObj ctx shared) ccSrcsNoNet)
               (C.append Target [netObj] sshdObjs)
       let aObjs = map Text Target (C.asmObj ctx shared) asmSrcs
       let sObjs = map Text Target (C.sharedObj ctx shared) sharedNames
       let cObjs =
             -- asm objects go last: hand-written `adr` (arm64 trap_entry.S ->
             -- panic_stack in .bss) only reaches +-1 MiB, so .text must stay small
             -- AFTER the last asm object — the ~1 MiB of quickjs text and the Rust
             -- staticlibs (wasm/fs/net) all go before
             append Target kObjs
               (append Target qjsObjs (append Target qjsGlueObjs sObjs))
       let objs = append Target cObjs aObjs
       let objRels =
             append Text (map Target Text (\t : Target -> t.name) cObjs)
               (map Target Text (\t : Target -> t.name) aObjs)
       let netLibs =
             if d.net
             then { deps = [C.dep netRs.staticlib]
                  , libs = ["net-kernel/libmoos_net.a"]
                  }
             else { deps = [] : List Dep, libs = [] : List Text }
       let linkRels =
             -- link order: c objects, Rust staticlibs, asm objects last
             C.append Text (map Target Text (\t : Target -> t.name) cObjs)
               (C.append Text netLibs.libs
                 (C.append Text
                   ["wasm-kernel/libmoos_wasm.a", "fs-kernel/libmoos_fs.a"]
                   (map Target Text (\t : Target -> t.name) aObjs)))
       let link =
             C.defaults //
               { name = "moosk"
               , deps =
                 append Dep (map Target Dep C.dep objs)
                   (append Dep [C.dep shared.wasmLib, C.dep shared.fsLib]
                     netLibs.deps)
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
                         ] linkRels))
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
                (append Target [link]
                  (append Target flatImage
                    (append Target [kernelPhony]
                      (if d.net then [dbPrep] else [] : List Target)))))
          , kernel = kernelPhony
          }
