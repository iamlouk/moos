-- configs/moosk/run.dhall — the interactive targets: boot the kernel under
-- QEMU, play snake, attach a debugger. These are duild targets like any other
-- (`duild build <variant> snake`), rendered as console-pool edges whose output
-- is never created, so ninja re-runs them every time.
--
-- The QEMU argv comes from the variant's schema (qemu.flags / qemu.smp /
-- qemu.mem / qemu.kernelArgs / qemu.vserialflags), so a variant that changes
-- its machine or devices changes these targets too.
let C = ./ctx.dhall

let Target = C.Target
let append = C.append

in  λ(ctx : C.Ctx) →
      let q = ctx.cfg.qemu

      -- a run target: argv, no outputs, console pool. The binary comes from
      -- the variant's schema, but `$QEMU` overrides it (the Makefile exports
      -- the patched cocoa build when it is present), so the step goes through
      -- a one-line sh exec rather than naming the binary directly.
      let runTarget =
            λ(name : Text) →
            λ(deps : List Text) →
            λ(argv : List Text) →
              C.defaults //
                { name = name
                , deps = deps
                , interactive = True
                , cmd =
                    [ C.step "/bin/sh"
                        (C.append Text
                          [ "-c", "exec \"\${QEMU:-" ++ C.qemuBinary ctx ++ "}\" \"$@\"", "qemu" ]
                          argv)
                    ]
                }

      -- plain boot: serial on this terminal, second shell on the vserial socket
      let run =
            runTarget "run" [ "kernel" ]
              (append Text (C.qemuFlags ctx q.smp) q.vserialflags)

      -- boot with the test dtb and the 9p share carrying the userspace bins
      -- (duild links them into tests/fixture/bin/<arch>/)
      let runInteractive =
            runTarget "run-interactive" [ "kernel", "dtb", "user" ]
              (append Text
                (append Text (C.qemuFlags ctx q.smp) [ "-dtb", ctx.b ++ "/moos.dtb" ])
                (append Text (C.shareFlags ctx) q.vserialflags))

      -- snake in a QEMU GUI window: the virtio-gpu scanout is the cocoa
      -- display, arrow keys typed in the window reach the guest via
      -- virtio-keyboard, and -append auto-runs the wasm snake via
      -- /chosen/bootargs. Single CPU: SMP key-event timing is racy for the
      -- interactive game.
      --
      -- NOTE: on macOS 26+ the stock Homebrew QEMU cocoa backend shows an
      -- all-black window; ~/dev/qemu/build-cocoa (branch cocoa-tahoe-fix)
      -- fixes it. Without it, use snake-vnc + a third-party VNC client.
      let snakeArgv =
            λ(display : List Text) →
              append Text
                (append Text
                  (append Text (C.dropFlag "-nographic" q.flags) display)
                  [ "-smp", "1", "-m", q.mem ])
                (append Text
                  (append Text (C.map Text Text (C.substBuild ctx) q.kernelArgs)
                              [ "-dtb", ctx.b ++ "/moos.dtb"
                              , "-append", "run-wasm /bin/snake-wasm.wasm"
                              ])
                  (append Text (C.shareFlags ctx)
                              [ "-monitor", "unix:" ++ ctx.b ++ "/snake-mon.sock,server=on,wait=off" ]))

      let snakeDeps = [ "kernel", "dtb", "user" ]

      let snake = runTarget "snake" snakeDeps (snakeArgv [ "-display", "cocoa", "-serial", "stdio" ])

      -- snake over VNC (works where cocoa is broken): serve the scanout on
      -- 127.0.0.1:5900 and connect with TigerVNC/RealVNC/Chicken (macOS Screen
      -- Sharing on 26+ refuses no-auth connections).
      let snakeVnc =
            runTarget "snake-vnc" snakeDeps
              (snakeArgv [ "-display", "none", "-vnc", "127.0.0.1:0", "-serial", "stdio" ])

      -- snake rendered as ANSI graphics in this terminal; serial goes to a log
      -- file so it does not clobber the curses screen
      let snakeCurses =
            runTarget "snake-curses" snakeDeps
              (snakeArgv [ "-display", "curses", "-serial", "file:" ++ ctx.b ++ "/snake-serial.log" ])

      -- QEMU suspended with the gdbstub on localhost:1234; attach with
      -- `make lldb` (or any gdb/lldb speaking the remote protocol)
      let gdb =
            runTarget "gdb" [ "kernel" ]
              (append Text (C.qemuFlags ctx q.smp) [ "-s", "-S" ])

      -- snake needs a display and a keyboard; variants without them get no
      -- snake targets rather than a target that boots into a black screen
      let snakeTargets : List Target =
            if    ctx.cfg.drivers.gpu && ctx.cfg.drivers.kbd
            then  [ snake, snakeVnc, snakeCurses ]
            else  [] : List Target

      in  { targets = append Target [ run, runInteractive, gdb ] snakeTargets }
