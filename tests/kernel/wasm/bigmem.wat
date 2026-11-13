;; A wasm guest with a 6 MiB linear memory. Instantiating it allocates the
;; memory as ONE 8 MiB buddy block, which no single 4 MiB arena can serve —
;; this is the regression test for the kernel heap's fixed-size arena
;; ceiling (see tests/kernel/heap.test, which runs it and checks that the
;; heap returns to baseline afterwards).
;;
;; The .wat IS the lit test: the RUN lines below build this file with
;; wat2wasm and run it through the kernel `run-wasm` command on all
;; three arches; FileCheck checks the guest output against the CHECK
;; lines. %S is this directory; the 9p share fixture is shared with
;; the other kernel tests.
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/bigmem.wasm
;; RUN: printf 'run-wasm /bigmem.wasm\nbye\n' | %{qemu-rv64} -dtb %{dtb-rv64} -share %t.fs | %{FileCheck} %s
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/bigmem.wasm
;; RUN: printf 'run-wasm /bigmem.wasm\nbye\n' | %{qemu-arm64} -dtb %{dtb-arm64} -share %t.fs | %{FileCheck} %s
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/bigmem.wasm
;; RUN: printf 'run-wasm /bigmem.wasm\nbye\n' | %{qemu-x86_64} -share %t.fs | %{FileCheck} %s
;; CHECK-DAG: bigmem: ok
;; CHECK-DAG: run-wasm: _start returned
;; CHECK: moosk: bye
(module
  (import "wasi_snapshot_preview1" "fd_write"
    (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit"
    (func $proc_exit (param i32)))
  (memory (export "memory") 96)  ;; 96 * 64 KiB = 6 MiB
  (data (i32.const 32) "bigmem: ok\n")
  (func (export "_start")
    ;; round-trip the last word: a memory that was not really backed (or
    ;; was truncated to the old arena size) fails here instead of silently
    (i32.store (i32.const 6291452) (i32.const 0x1234))
    (if (i32.ne (i32.load (i32.const 6291452)) (i32.const 0x1234))
      (then (call $proc_exit (i32.const 1))))
    (i32.store (i32.const 0) (i32.const 32))  ;; iovec base
    (i32.store (i32.const 4) (i32.const 11))  ;; iovec len
    (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8))
    (drop)
    (call $proc_exit (i32.const 0))
  )
)
