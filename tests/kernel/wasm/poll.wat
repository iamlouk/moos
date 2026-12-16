;; WASI p2 poll_oneoff (wasi:io/poll) in-kernel coverage, single arm64 leg,
;; driven through the kernel `run-wasm`. Deterministic by construction:
;;  p1  fd_write on stdout (fd 1) fires immediately (console POLLOUT)
;;  p2  fd_read on a regular file fd (path-open'd hello.txt) fires (files
;;      are always ready)
;;  p3  fd_read on a bad fd (99) -> one event with error EBADF (POLLNVAL)
;;  p4  clock-only subscription (monotonic, 25 ms) -> one clock event after
;;      >= 20 ms elapsed (uptime clock is ms-granular; no fixed-sleep assert)
;;  p5  fd_read on stdin (fd 0) + a 30 ms clock: while the guest runs the
;;      feeder holds all further input (prompt-paced), so stdin is NOT
;;      ready and exactly the clock event fires
;;  p6  nsubscriptions = 0 -> EINVAL
;;  p7  out-of-bounds `in` pointer -> EFAULT
;; Each pN prints "pN-ok" only when every check of that phase holds.
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/poll.wasm
;; RUN: printf 'run-wasm /poll.wasm\nbye\n' | %{qemu-arm64} -dtb %{dtb-arm64} -share %t.fs | %{FileCheck} %s
;; CHECK: p1-ok
;; CHECK: p2-ok
;; CHECK: p3-ok
;; CHECK: p4-ok
;; CHECK: p5-ok
;; CHECK: p6-ok
;; CHECK: p7-ok
;; CHECK: run-wasm: _start returned
;; CHECK: moosk: bye
(module
  (import "wasi:io/poll@0.2.0" "poll-oneoff" (func $poll_oneoff (param i32 i32 i32 i32) (result i32)))
  (import "wasi:clocks/monotonic-clock@0.2.0" "now" (func $mononow (result i64)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-close" (func $fd_close (param i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "path-open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (memory (export "memory") 1)
  ;; layout: iovec @0, nwritten @8, out-fd @16, strings @64+, subs @1024
  ;; (4 x 48), events @2048 (4 x 32), nevents @3000
  (data (i32.const 64) "p1-ok\n")
  (data (i32.const 70) "p1-FAIL\n")
  (data (i32.const 78) "p2-ok\n")
  (data (i32.const 84) "p2-FAIL\n")
  (data (i32.const 92) "p3-ok\n")
  (data (i32.const 98) "p3-FAIL\n")
  (data (i32.const 106) "p4-ok\n")
  (data (i32.const 112) "p4-FAIL\n")
  (data (i32.const 120) "p5-ok\n")
  (data (i32.const 126) "p5-FAIL\n")
  (data (i32.const 134) "p6-ok\n")
  (data (i32.const 140) "p6-FAIL\n")
  (data (i32.const 148) "p7-ok\n")
  (data (i32.const 154) "p7-FAIL\n")
  (data (i32.const 200) "hello.txt")
  (data (i32.const 220) "open-fail\n")

  (func $emit (param $p i32) (param $l i32)
    (i32.store (i32.const 0) (local.get $p))
    (i32.store (i32.const 4) (local.get $l))
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8))))

  (func $report (param $ok i32) (param $okp i32) (param $okl i32) (param $fp i32) (param $fl i32)
    (if (i32.eqz (local.get $ok))
      (then (call $emit (local.get $fp) (local.get $fl)))
      (else (call $emit (local.get $okp) (local.get $okl)))))

  ;; subscription i (base 1024, 48-byte stride): fd_read/fd_write
  (func $sub_fd (param $i i32) (param $kind i32) (param $fd i32) (param $ud i64)
    (local $b i32)
    (local.set $b (i32.add (i32.const 1024) (i32.mul (local.get $i) (i32.const 48))))
    (i64.store (local.get $b) (local.get $ud))
    (i32.store8 (i32.add (local.get $b) (i32.const 8)) (local.get $kind))
    (i32.store (i32.add (local.get $b) (i32.const 16)) (local.get $fd)))

  ;; subscription i: monotonic clock, relative timeout (ns)
  (func $sub_clock (param $i i32) (param $timeout i64) (param $ud i64)
    (local $b i32)
    (local.set $b (i32.add (i32.const 1024) (i32.mul (local.get $i) (i32.const 48))))
    (i64.store (local.get $b) (local.get $ud))
    (i32.store8 (i32.add (local.get $b) (i32.const 8)) (i32.const 0)) ;; clock
    (i32.store (i32.add (local.get $b) (i32.const 16)) (i32.const 1)) ;; monotonic
    (i64.store (i32.add (local.get $b) (i32.const 24)) (local.get $timeout)))

  (func $ev_kind (param $i i32) (result i32)
    (i32.load8_u (i32.add (i32.const 2048) (i32.add (i32.mul (local.get $i) (i32.const 32)) (i32.const 10)))))
  (func $ev_err (param $i i32) (result i32)
    (i32.load16_u (i32.add (i32.const 2048) (i32.add (i32.mul (local.get $i) (i32.const 32)) (i32.const 8)))))
  (func $ev_nbytes (param $i i32) (result i64)
    (i64.load (i32.add (i32.const 2048) (i32.add (i32.mul (local.get $i) (i32.const 32)) (i32.const 16)))))
  (func $nev (result i32) (i32.load (i32.const 3000)))

  ;; p1: fd_write on stdout fires immediately
  (func $t1
    (local $ok i32)
    (call $sub_fd (i32.const 0) (i32.const 2) (i32.const 1) (i64.const 1))
    (local.set $ok (call $poll_oneoff (i32.const 1024) (i32.const 2048) (i32.const 1) (i32.const 3000)))
    (local.set $ok (i32.eqz (local.get $ok))) ;; errno 0
    (local.set $ok (i32.and (local.get $ok) (i32.eq (call $nev) (i32.const 1))))
    (local.set $ok (i32.and (local.get $ok) (i32.eq (call $ev_kind (i32.const 0)) (i32.const 2))))
    (local.set $ok (i32.and (local.get $ok) (i32.eqz (call $ev_err (i32.const 0)))))
    (local.set $ok (i32.and (local.get $ok) (i64.eq (call $ev_nbytes (i32.const 0)) (i64.const 1))))
    (call $report (local.get $ok) (i32.const 64) (i32.const 6) (i32.const 70) (i32.const 8)))

  ;; p2: fd_read on an opened regular file fires (always ready)
  (func $t2
    (local $ok i32)
    (local $fd i32)
    (local.set $ok (call $path_open (i32.const 3) (i32.const 0) (i32.const 200) (i32.const 9)
      (i32.const 0) (i64.const 2) (i64.const 0) (i32.const 0) (i32.const 16)))
    (if (i32.ne (local.get $ok) (i32.const 0))
      (then (call $emit (i32.const 220) (i32.const 10)) (return)))
    (local.set $fd (i32.load (i32.const 16)))
    (call $sub_fd (i32.const 0) (i32.const 1) (local.get $fd) (i64.const 2))
    (local.set $ok (call $poll_oneoff (i32.const 1024) (i32.const 2048) (i32.const 1) (i32.const 3000)))
    (local.set $ok (i32.eqz (local.get $ok)))
    (local.set $ok (i32.and (local.get $ok) (i32.eq (call $nev) (i32.const 1))))
    (local.set $ok (i32.and (local.get $ok) (i32.eq (call $ev_kind (i32.const 0)) (i32.const 1))))
    (local.set $ok (i32.and (local.get $ok) (i32.eqz (call $ev_err (i32.const 0)))))
    (drop (call $fd_close (local.get $fd)))
    (call $report (local.get $ok) (i32.const 78) (i32.const 6) (i32.const 84) (i32.const 8)))

  ;; p3: fd_read on bad fd 99 -> one fd_read event with error EBADF (8)
  (func $t3
    (local $ok i32)
    (call $sub_fd (i32.const 0) (i32.const 1) (i32.const 99) (i64.const 3))
    (local.set $ok (call $poll_oneoff (i32.const 1024) (i32.const 2048) (i32.const 1) (i32.const 3000)))
    (local.set $ok (i32.eqz (local.get $ok)))
    (local.set $ok (i32.and (local.get $ok) (i32.eq (call $nev) (i32.const 1))))
    (local.set $ok (i32.and (local.get $ok) (i32.eq (call $ev_kind (i32.const 0)) (i32.const 1))))
    (local.set $ok (i32.and (local.get $ok) (i32.eq (call $ev_err (i32.const 0)) (i32.const 8))))
    (call $report (local.get $ok) (i32.const 92) (i32.const 6) (i32.const 98) (i32.const 8)))

  ;; p4: clock-only (25 ms) -> one clock event after >= 20 ms
  (func $t4
    (local $ok i32)
    (local $t0 i64)
    (local $t1 i64)
    (call $sub_clock (i32.const 0) (i64.const 25000000) (i64.const 4))
    (local.set $t0 (call $mononow))
    (local.set $ok (call $poll_oneoff (i32.const 1024) (i32.const 2048) (i32.const 1) (i32.const 3000)))
    (local.set $t1 (call $mononow))
    (local.set $ok (i32.eqz (local.get $ok)))
    (local.set $ok (i32.and (local.get $ok) (i32.eq (call $nev) (i32.const 1))))
    (local.set $ok (i32.and (local.get $ok) (i32.eqz (call $ev_kind (i32.const 0)))))
    (local.set $ok (i32.and (local.get $ok)
      (i64.ge_u (i64.div_u (i64.sub (local.get $t1) (local.get $t0)) (i64.const 1000000)) (i64.const 20))))
    (call $report (local.get $ok) (i32.const 106) (i32.const 6) (i32.const 112) (i32.const 8)))

  ;; p5: stdin fd_read + 30 ms clock -> only the clock fires (no input while
  ;; the guest runs), exactly one event of kind clock
  (func $t5
    (local $ok i32)
    (call $sub_fd (i32.const 0) (i32.const 1) (i32.const 0) (i64.const 5))
    (call $sub_clock (i32.const 1) (i64.const 30000000) (i64.const 6))
    (local.set $ok (call $poll_oneoff (i32.const 1024) (i32.const 2048) (i32.const 2) (i32.const 3000)))
    (local.set $ok (i32.eqz (local.get $ok)))
    (local.set $ok (i32.and (local.get $ok) (i32.eq (call $nev) (i32.const 1))))
    (local.set $ok (i32.and (local.get $ok) (i32.eqz (call $ev_kind (i32.const 0)))))
    (call $report (local.get $ok) (i32.const 120) (i32.const 6) (i32.const 126) (i32.const 8)))

  ;; p6: nsubscriptions = 0 -> EINVAL (28)
  (func $t6
    (local $ok i32)
    (local.set $ok (call $poll_oneoff (i32.const 1024) (i32.const 2048) (i32.const 0) (i32.const 3000)))
    (local.set $ok (i32.eq (local.get $ok) (i32.const 28)))
    (call $report (local.get $ok) (i32.const 134) (i32.const 6) (i32.const 140) (i32.const 8)))

  ;; p7: out-of-bounds `in` pointer -> EFAULT (21)
  (func $t7
    (local $ok i32)
    (local.set $ok (call $poll_oneoff (i32.const 65530) (i32.const 2048) (i32.const 1) (i32.const 3000)))
    (local.set $ok (i32.eq (local.get $ok) (i32.const 21)))
    (call $report (local.get $ok) (i32.const 148) (i32.const 6) (i32.const 154) (i32.const 8)))

  (func (export "_start")
    (call $t1)
    (call $t2)
    (call $t3)
    (call $t4)
    (call $t5)
    (call $t6)
    (call $t7))
)
