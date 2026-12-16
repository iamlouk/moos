;; wasi:sockets (p2) in-kernel test, arm64 only (new target-independent tests
;; default to arm64, 2026-12-15). One guest exercises the wasip2 TCP surface
;; over the smoltcp stack through QEMU slirp, both legs:
;;   - outbound: create-tcp-socket + connect to 10.0.2.2:{port} (the host echo
;;     server of tests/run-wasi-sock-qemu.py on the ephemeral port it picked and
;;     substituted here before assembling the module; slirp maps 10.0.2.2 to
;;     host loopback), fd-write "wasi-tcp-hello", fd-read the echo back byte-
;;     for-byte, fd-close;
;;   - inbound: create + listen on port 2223, print "sock-listening" (the
;;     runner starts its hostfwd client on that marker), accept, fd-read the
;;     client's "wasi-ping", write it back, fd-close. The client checks the
;;     echo and prints host-client-ok.
;; The net device is attached via extra QEMU args here, not in the variant
;; flags, so per-arch "virtio devices: N" boot counts stay unchanged.
;;
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs
;; the helper picks both host ports, substitutes them into this file and the
;; QEMU args, and runs wat2wasm itself: the module bakes the outbound port in
;; RUN: printf 'net addr 10.0.2.15 10.0.2.2\nrun-wasm /wasi-sockets.wasm\nbye\n' | python3 %S/../../run-wasi-sock-qemu.py --wat %s --wasm %t.fs/wasi-sockets.wasm %{qemu-arm64} -netdev user,id=n0,hostfwd=tcp:127.0.0.1:{hostfwd}-:2223 -device virtio-net-device,netdev=n0 -dtb %{dtb-arm64} -share %t.fs | %{FileCheck} %s
;; CHECK: moosk: virtio-net up
;; CHECK: net: ip 10.0.2.15 gw 10.0.2.2
;; CHECK: sock-connect-ok
;; CHECK: sock-listening
;; CHECK: sock-accept-ok
;; CHECK: run-wasm: exited (42)
;; CHECK: moosk: bye
;; CHECK: host-client-ok
(module
  (import "wasi:cli/stdio@0.2.0" "stdout" (func $stdout (result i32)))
  (import "wasi:cli/exit@0.2.0" "exit" (func $exit (param i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-close" (func $fd_close (param i32) (result i32)))
  (import "wasi:sockets/instance@0.2.0" "network" (func $network (result i32)))
  (import "wasi:sockets/tcp-create-socket@0.2.0" "create-tcp-socket" (func $create (param i32 i32) (result i32)))
  (import "wasi:sockets/tcp@0.2.0" "connect" (func $connect (param i32 i32 i32 i32) (result i32)))
  (import "wasi:sockets/tcp@0.2.0" "listen" (func $listen (param i32 i32 i32) (result i32)))
  (import "wasi:sockets/tcp@0.2.0" "accept" (func $accept (param i32 i32) (result i32)))
  (memory (export "memory") 1)
  ;; iovec for $emit at 0, for socket read/write at 8; scratch: out-fd 500,
  ;; nwritten/nread 504; rx buffer at 2048
  (data (i32.const 256) "sock-connect-ok\n")
  (data (i32.const 288) "sock-listening\n")
  (data (i32.const 320) "sock-accept-ok\n")
  (data (i32.const 352) "wasi-tcp-hello")
  (data (i32.const 400) "\0a\00\02\02") ;; 10.0.2.2 as 4 raw octets
  ;; write (ptr,len) to stdout
  (func $emit (param $ptr i32) (param $len i32)
    (i32.store (i32.const 0) (local.get $ptr))
    (i32.store (i32.const 4) (local.get $len))
    (drop (call $fd_write (call $stdout) (i32.const 0) (i32.const 1) (i32.const 504))))
  ;; exit(code) when !ok
  (func $check (param $ok i32) (param $code i32)
    (if (i32.eqz (local.get $ok)) (then (call $exit (local.get $code)))))
  (func (export "_start") (local $fd i32) (local $n i32) (local $i i32)
    ;; wasi:sockets/instance network() -> 0 (the single interface)
    (call $check (i32.eq (call $network) (i32.const 0)) (i32.const 1))
    ;; outbound leg: create-tcp-socket + connect to the host echo server
    (call $check (i32.eq (call $create (i32.const 1) (i32.const 500)) (i32.const 0)) (i32.const 2))
    (local.set $fd (i32.load (i32.const 500)))
    (call $check (i32.ge_u (local.get $fd) (i32.const 64)) (i32.const 2))
    (call $check
      (i32.eq (call $connect (local.get $fd) (i32.const 400) (i32.const 4) (i32.const {port}))
              (i32.const 0))
      (i32.const 3))
    ;; fd-write "wasi-tcp-hello" (14 bytes at 352)
    (i32.store (i32.const 8) (i32.const 352))
    (i32.store (i32.const 12) (i32.const 14))
    (call $check (i32.eq (call $fd_write (local.get $fd) (i32.const 8) (i32.const 1) (i32.const 504)) (i32.const 0)) (i32.const 4))
    (call $check (i32.eq (i32.load (i32.const 504)) (i32.const 14)) (i32.const 4))
    ;; fd-read the echo into 2048, expect the same 14 bytes
    (i32.store (i32.const 8) (i32.const 2048))
    (i32.store (i32.const 12) (i32.const 64))
    (call $check (i32.eq (call $fd_read (local.get $fd) (i32.const 8) (i32.const 1) (i32.const 504)) (i32.const 0)) (i32.const 5))
    (local.set $n (i32.load (i32.const 504)))
    (call $check (i32.eq (local.get $n) (i32.const 14)) (i32.const 6))
    (local.set $i (i32.const 0))
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (i32.const 14)))
        (call $check
          (i32.eq (i32.load8_u (i32.add (i32.const 2048) (local.get $i)))
                  (i32.load8_u (i32.add (i32.const 352) (local.get $i))))
          (i32.const 7))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    (call $emit (i32.const 256) (i32.const 16))
    (call $check (i32.eq (call $fd_close (local.get $fd)) (i32.const 0)) (i32.const 8))
    ;; inbound leg: listen on 2223, accept the hostfwd client, echo it back
    (call $check (i32.eq (call $create (i32.const 1) (i32.const 500)) (i32.const 0)) (i32.const 9))
    (local.set $fd (i32.load (i32.const 500)))
    (call $check (i32.eq (call $listen (local.get $fd) (i32.const 2223) (i32.const 1)) (i32.const 0)) (i32.const 10))
    (call $emit (i32.const 288) (i32.const 15))
    (call $check (i32.eq (call $accept (local.get $fd) (i32.const 500)) (i32.const 0)) (i32.const 11))
    (local.set $fd (i32.load (i32.const 500)))
    ;; read what the client sent, write it back
    (i32.store (i32.const 8) (i32.const 2048))
    (i32.store (i32.const 12) (i32.const 64))
    (call $check (i32.eq (call $fd_read (local.get $fd) (i32.const 8) (i32.const 1) (i32.const 504)) (i32.const 0)) (i32.const 12))
    (local.set $n (i32.load (i32.const 504)))
    (call $check (i32.gt_u (local.get $n) (i32.const 0)) (i32.const 12))
    (i32.store (i32.const 8) (i32.const 2048))
    (i32.store (i32.const 12) (local.get $n))
    (call $check (i32.eq (call $fd_write (local.get $fd) (i32.const 8) (i32.const 1) (i32.const 504)) (i32.const 0)) (i32.const 13))
    (call $check (i32.eq (i32.load (i32.const 504)) (local.get $n)) (i32.const 13))
    (call $emit (i32.const 320) (i32.const 15))
    (call $check (i32.eq (call $fd_close (local.get $fd)) (i32.const 0)) (i32.const 14))
    (call $exit (i32.const 42))
  )
)
