;; wasm hello world for the moosk run-wasm test: writes one line via
;; wasi_snapshot_preview1 fd_write and exits 0. Integer-only (the
;; kernel build rejects float-typed modules — MOOSK_WASM_NOFP).
;;
;; The .wat IS the lit test: the RUN lines below build this file with
;; wat2wasm and run it through the kernel `run-wasm` command on all
;; three arches; FileCheck checks the guest output against the CHECK
;; lines. %S is this directory; the 9p share fixture is shared with
;; the other kernel tests.
;; RUN: rm -rf %t.fs && cp -R %S/../fixture %t.fs && wat2wasm %s -o %t.fs/hello.wasm
;; RUN: printf 'run-wasm /hello.wasm\nbye\n' | %{qemu-rv64} -dtb %{dtb-rv64} -share %t.fs | %{FileCheck} %s
;; RUN: rm -rf %t.fs && cp -R %S/../fixture %t.fs && wat2wasm %s -o %t.fs/hello.wasm
;; RUN: printf 'run-wasm /hello.wasm\nbye\n' | %{qemu-arm64} -dtb %{dtb-arm64} -share %t.fs | %{FileCheck} %s
;; RUN: rm -rf %t.fs && cp -R %S/../fixture %t.fs && wat2wasm %s -o %t.fs/hello.wasm
;; RUN: printf 'run-wasm /hello.wasm\nbye\n' | %{qemu-x86_64} -share %t.fs | %{FileCheck} %s
;; CHECK-DAG: Hello from wasm!
;; CHECK-DAG: run-wasm: exited (0)
;; CHECK: moosk: bye
(module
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
