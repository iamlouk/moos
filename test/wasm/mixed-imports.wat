;; Regression test for the wasi installer indexing: a NON-wasi func
;; import ("env" "foo") comes FIRST, so the wasi handlers must land at
;; func-import indices 1 and 2, not 0 and 1. With the old off-by-
;; imports bug, $fd_write dispatched to the wrong host slot and the
;; line never appeared. Integer-only (kernel build is MOOSK_WASM_NOFP).
;;
;; RUN: rm -rf %t.fs && cp -R %S/../fixture %t.fs && wat2wasm %s -o %t.fs/mixed.wasm
;; RUN: printf 'run-wasm /mixed.wasm\nbye\n' | %{qemu-rv64} -dtb %{dtb-rv64} -share %t.fs | %{FileCheck} %s
;; RUN: rm -rf %t.fs && cp -R %S/../fixture %t.fs && wat2wasm %s -o %t.fs/mixed.wasm
;; RUN: printf 'run-wasm /mixed.wasm\nbye\n' | %{qemu-arm64} -dtb %{dtb-arm64} -share %t.fs | %{FileCheck} %s
;; RUN: rm -rf %t.fs && cp -R %S/../fixture %t.fs && wat2wasm %s -o %t.fs/mixed.wasm
;; RUN: printf 'run-wasm /mixed.wasm\nbye\n' | %{qemu-x86_64} -share %t.fs | %{FileCheck} %s
;; CHECK-DAG: Hello from wasm!
;; CHECK-DAG: run-wasm: exited (0)
;; CHECK: moosk: bye
(module
  (import "env" "foo"
    (func $foo (param i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_write"
    (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit"
    (func $proc_exit (param i32)))
  (memory (export "memory") 1)
  (data (i32.const 32) "Hello from wasm!\n")
  (func (export "_start")
    (i32.store (i32.const 0) (i32.const 32))  ;; iovec base
    (i32.store (i32.const 4) (i32.const 17))  ;; iovec len
    (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8))
    (drop)
    (call $proc_exit (i32.const 0))
  )
)
