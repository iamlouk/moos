;; wasm floating-point smoke test for the kernel: the Rust engine does
;; hardware FP on all three targets (rv64 lp64d, arm64, x86_64 SSE2 in
;; the staticlib). f64: trunc(sqrt(2)*1e6) == 1414213; f32: (0.5+0.25)*4
;; == 3.0 exactly. Prints fp OK vs fp BAD.
;;
;; The .wat IS the lit test (see hello.wat): RUN lines build this file
;; with wat2wasm and run it through `run-wasm` on all three arches plus
;; `run-wasm --jit` on arm64.
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/fp.wasm
;; RUN: printf 'run-wasm /fp.wasm\nbye\n' | %{qemu-rv64} -dtb %{dtb-rv64} -share %t.fs | %{FileCheck} %s
;; RUN: printf 'run-wasm /fp.wasm --jit\nbye\n' | %{qemu-rv64} -dtb %{dtb-rv64} -share %t.fs | %{FileCheck} %s
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/fp.wasm
;; RUN: printf 'run-wasm /fp.wasm\nbye\n' | %{qemu-arm64} -dtb %{dtb-arm64} -share %t.fs | %{FileCheck} %s
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/fp.wasm
;; RUN: printf 'run-wasm /fp.wasm\nbye\n' | %{qemu-x86_64} -share %t.fs | %{FileCheck} %s
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/fp.wasm
;; RUN: printf 'run-wasm /fp.wasm --jit\nbye\n' | %{qemu-arm64} -dtb %{dtb-arm64} -share %t.fs | %{FileCheck} %s
;; CHECK: fp OK
;; CHECK: run-wasm: _start returned
;; CHECK: moosk: bye
(module
  (import "wasi_snapshot_preview1" "fd_write"
    (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit"
    (func $proc_exit (param i32)))
  (memory 1)
  (data (i32.const 32) "fp BAD\n")
  (data (i32.const 64) "fp OK\n")
  (func (export "_start")
    (local $ok i32)
    (local.set $ok
      (i32.eq (i32.trunc_f64_s
                (f64.mul (f64.sqrt (f64.const 2)) (f64.const 1000000)))
              (i32.const 1414213)))
    (local.set $ok
      (i32.and (local.get $ok)
        (f32.eq (f32.const 3)
                (f32.mul (f32.add (f32.const 0.5) (f32.const 0.25))
                         (f32.const 4)))))
    (i32.store (i32.const 0)
      (if (result i32) (local.get $ok)
        (then (i32.const 64))
        (else (i32.const 32))))
    (i32.store (i32.const 4) (i32.const 7)) ;; iovec len
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1)
                          (i32.const 8)))
    (call $proc_exit (i32.const 0))))
