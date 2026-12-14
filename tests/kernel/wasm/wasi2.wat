;; WASI preview 2 in-kernel test: one guest exercising the wasip2 surface
;; (wasi:cli stdio/args/exit, wasi:clocks, wasi:random, wasi:filesystem
;; path-open + fd-read/write/seek/close over the moosk VFS/9p) in sequence.
;; Run with two extra args so args-sizes-get reports argc=3 ("aa"/"bbb").
;;
;; The .wat IS the lit test: the RUN lines below build this file with
;; wat2wasm and run it through the kernel `run-wasm` command on all
;; three arches; FileCheck checks the guest output against the CHECK
;; lines. %S is this directory; the 9p share fixture is shared with
;; the other kernel tests (fixture/hello.txt = "moosk 9p works\n").
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/wasi2.wasm
;; RUN: printf 'run-wasm /wasi2.wasm aa bbb\nbye\n' | %{qemu-rv64} -dtb %{dtb-rv64} -share %t.fs | %{FileCheck} %s
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/wasi2.wasm
;; RUN: printf 'run-wasm /wasi2.wasm aa bbb\nbye\n' | %{qemu-arm64} -dtb %{dtb-arm64} -share %t.fs | %{FileCheck} %s
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/wasi2.wasm
;; RUN: printf 'run-wasm /wasi2.wasm aa bbb\nbye\n' | %{qemu-x86_64} -share %t.fs | %{FileCheck} %s
;; CHECK-DAG: p2-stdio-ok
;; CHECK-DAG: p2-args-ok
;; CHECK-DAG: p2-clock-ok
;; CHECK-DAG: p2-rand-ok
;; CHECK-DAG: moosk 9p works
;; CHECK-DAG: rks
;; CHECK-DAG: p2-noent-ok
;; CHECK-DAG: run-wasm: exited (42)
;; CHECK: moosk: bye
(module
  (import "wasi:cli/stdio@0.2.0" "stdout" (func $stdout (result i32)))
  (import "wasi:cli/args@0.2.0" "args-sizes-get" (func $asz (param i32 i32) (result i32)))
  (import "wasi:cli/args@0.2.0" "args-get" (func $agt (param i32 i32) (result i32)))
  (import "wasi:clocks/wall-clock@0.2.0" "now" (func $wallnow (result i64)))
  (import "wasi:random/random@0.2.0" "get-random-bytes" (func $rndb (param i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-seek" (func $fd_seek (param i32 i64 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-close" (func $fd_close (param i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "path-open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "wasi:cli/exit@0.2.0" "exit" (func $exit (param i32)))
  (memory (export "memory") 1)
  ;; iovec for $emit at 0, for file reads at 8; scratch at 500+
  (data (i32.const 256) "p2-stdio-ok\n")
  (data (i32.const 280) "p2-args-ok\n")
  (data (i32.const 300) "p2-clock-ok\n")
  (data (i32.const 320) "p2-rand-ok\n")
  (data (i32.const 340) "p2-noent-ok\n")
  (data (i32.const 360) "hello.txt")
  (data (i32.const 380) "nope.txt")
  ;; write (ptr,len) to stdout; nwritten out at 504
  (func $emit (param $ptr i32) (param $len i32)
    (i32.store (i32.const 0) (local.get $ptr))
    (i32.store (i32.const 4) (local.get $len))
    (drop (call $fd_write (call $stdout) (i32.const 0) (i32.const 1) (i32.const 504))))
  ;; exit(code) when !ok
  (func $check (param $ok i32) (param $code i32)
    (if (i32.eqz (local.get $ok)) (then (call $exit (local.get $code)))))
  (func (export "_start") (local $p i32)
    ;; stdio: emit via the stdout() getter
    (call $emit (i32.const 256) (i32.const 12))
    ;; args: argc must be 3 (module path + "aa" + "bbb"), argv[1] = "aa"
    (drop (call $asz (i32.const 508) (i32.const 512)))
    (call $check (i32.eq (i32.load (i32.const 508)) (i32.const 3)) (i32.const 2))
    (drop (call $agt (i32.const 520) (i32.const 536)))
    (local.set $p (i32.load (i32.const 524)))
    (call $check
      (i32.and (i32.eq (i32.load8_u (local.get $p)) (i32.const 0x61))
               (i32.eq (i32.load8_u (i32.add (local.get $p) (i32.const 1))) (i32.const 0x61)))
      (i32.const 3))
    (call $emit (i32.const 280) (i32.const 11))
    ;; clock: wall-clock now() must be nonzero
    (call $check (i64.ne (call $wallnow) (i64.const 0)) (i32.const 4))
    (call $emit (i32.const 300) (i32.const 12))
    ;; random: get-random-bytes(400, 8) -> SUCCESS
    (call $check (i32.eq (call $rndb (i32.const 400) (i32.const 8)) (i32.const 0)) (i32.const 5))
    (call $emit (i32.const 320) (i32.const 11))
    ;; filesystem: path-open("hello.txt") via preopen fd 3, rights=FD_READ
    (call $check
      (i32.eq (call $path_open (i32.const 3) (i32.const 0) (i32.const 360) (i32.const 9)
                 (i32.const 0) (i64.const 2) (i64.const 0) (i32.const 0) (i32.const 500))
              (i32.const 0))
      (i32.const 6))
    ;; fd-read 15 bytes (whole "moosk 9p works\n"), then write them to stdout
    (i32.store (i32.const 8) (i32.const 400))
    (i32.store (i32.const 12) (i32.const 15))
    (call $check (i32.eq (call $fd_read (i32.load (i32.const 500)) (i32.const 8) (i32.const 1) (i32.const 504))
                        (i32.const 0))
                 (i32.const 7))
    (call $check (i32.eq (i32.load (i32.const 504)) (i32.const 15)) (i32.const 8))
    (call $emit (i32.const 400) (i32.const 15))
    ;; fd-seek END -4 -> offset 11, read 4 more ("rks\n"), write out
    (call $check (i32.eq (call $fd_seek (i32.load (i32.const 500)) (i64.const -4) (i32.const 2) (i32.const 560))
                        (i32.const 0))
                 (i32.const 9))
    (call $check (i64.eq (i64.load (i32.const 560)) (i64.const 11)) (i32.const 10))
    (i32.store (i32.const 12) (i32.const 4))
    (call $check (i32.eq (call $fd_read (i32.load (i32.const 500)) (i32.const 8) (i32.const 1) (i32.const 504))
                        (i32.const 0))
                 (i32.const 11))
    (call $emit (i32.const 400) (i32.const 4))
    (call $check (i32.eq (call $fd_close (i32.load (i32.const 500))) (i32.const 0)) (i32.const 12))
    ;; path-open("nope.txt") -> ENOENT (44)
    (call $check
      (i32.eq (call $path_open (i32.const 3) (i32.const 0) (i32.const 380) (i32.const 8)
                 (i32.const 0) (i64.const 2) (i64.const 0) (i32.const 0) (i32.const 500))
              (i32.const 44))
      (i32.const 13))
    (call $emit (i32.const 340) (i32.const 12))
    (call $exit (i32.const 42))
  )
)
