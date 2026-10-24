;; wasm hello world for the moosk run-wasm test: writes one line via
;; wasi_snapshot_preview1 fd_write and exits 0. Integer-only (the
;; kernel build rejects float-typed modules — MOOSK_WASM_NOFP).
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
