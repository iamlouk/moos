;; wasm JIT smoke test for the arm64 kernel backend (the Rust JIT is
;; arm64-only for now; rv64 JIT is parked): integer math with recursion,
;; a br_if loop, memory round-trip, div/rem, and a data branch — the
;; result selects OK vs BAD in the printed line.
;;
;; The .wat IS the lit test (see hello.wat): RUN lines build this file
;; with wat2wasm and run it through `run-wasm` on all three arches plus
;; `run-wasm --jit` on arm64 under full-system QEMU; FileCheck checks
;; the guest output.
;;
;; expected: fac(10) = 3628800, sum of squares 1..10 = 385,
;; 100/7 = 14, 100%7 = 2 — total 3629201.
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/jit.wasm
;; RUN: printf 'run-wasm /jit.wasm\nbye\n' | %{qemu-rv64} -dtb %{dtb-rv64} -share %t.fs | %{FileCheck} %s
;; RUN: printf 'run-wasm /jit.wasm --jit\nbye\n' | %{qemu-rv64} -dtb %{dtb-rv64} -share %t.fs | %{FileCheck} %s
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/jit.wasm
;; RUN: printf 'run-wasm /jit.wasm\nbye\n' | %{qemu-arm64} -dtb %{dtb-arm64} -share %t.fs | %{FileCheck} %s
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/jit.wasm
;; RUN: printf 'run-wasm /jit.wasm\nbye\n' | %{qemu-x86_64} -share %t.fs | %{FileCheck} %s
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/jit.wasm
;; RUN: printf 'run-wasm /jit.wasm --jit\nbye\n' | %{qemu-arm64} -dtb %{dtb-arm64} -share %t.fs | %{FileCheck} %s
;; CHECK: jit math OK
;; CHECK: run-wasm: _start returned
;; CHECK: moosk: bye
(module
  (import "wasi_snapshot_preview1" "fd_write"
    (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit"
    (func $proc_exit (param i32)))
  (memory (export "memory") 1)
  (data (i32.const 32) "jit math BAD\n")
  (data (i32.const 64) "jit math OK\n")
  (func $fac (param i64) (result i64)
    (if (result i64) (i64.eqz (local.get 0))
      (then (i64.const 1))
      (else (i64.mul (local.get 0)
                     (call $fac (i64.sub (local.get 0)
                                         (i64.const 1)))))))
  (func (export "_start")
    (local $sum i32) (local $i i32) (local $total i64)
    (loop
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (local.set $sum (i32.add (local.get $sum)
                               (i32.mul (local.get $i)
                                        (local.get $i))))
      (br_if 0 (i32.lt_s (local.get $i) (i32.const 10))))
    (i32.store (i32.const 16) (local.get $sum))
    (local.set $total (call $fac (i64.const 10)))
    (local.set $total (i64.add (local.get $total)
                               (i64.extend_i32_s
                                 (i32.load (i32.const 16)))))
    (local.set $total (i64.add (local.get $total)
                               (i64.extend_i32_s
                                 (i32.div_s (i32.const 100)
                                            (i32.const 7)))))
    (local.set $total (i64.add (local.get $total)
                               (i64.extend_i32_s
                                 (i32.rem_s (i32.const 100)
                                            (i32.const 7)))))
    (i32.store (i32.const 0) ;; iovec base = the selected string
      (if (result i32) (i64.eq (local.get $total) (i64.const 3629201))
        (then (i32.const 64))
        (else (i32.const 32))))
    (i32.store (i32.const 4) (i32.const 13)) ;; iovec len
    (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1)
                     (i32.const 8))
    (drop)
    (call $proc_exit (i32.const 0))
  )
)
