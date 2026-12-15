;; CI hello world: hand-written wasm that prints the fixed marker
;; "moos-hello-wasm-ok" via wasi_snapshot_preview1 fd_write and exits 0.
;; The CI workflow assembles this with wat2wasm into hello.wasm next to this
;; file (gitignored); QEMU shares <repo>/user over 9p (mount_tag=hostshare,
;; mounted at / by the kernel) and the CI device tree's /chosen/moos,ci-wasm
;; = "/hello-wasm/hello.wasm" makes the kernel run it at boot and power off.
(module
  (import "wasi_snapshot_preview1" "fd_write"
    (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit"
    (func $proc_exit (param i32)))
  (memory (export "memory") 1)
  (data (i32.const 8) "moos-hello-wasm-ok\n")
  (func (export "_start")
    (i32.store (i32.const 0) (i32.const 8))   ;; iovec base
    (i32.store (i32.const 4) (i32.const 18))  ;; iovec len
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 20)))
    (call $proc_exit (i32.const 0))
  )
)
