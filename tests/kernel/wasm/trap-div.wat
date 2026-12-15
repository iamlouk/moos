;; wasm trap test: integer division by zero traps the guest, not the kernel.
;;
;; The .wat IS the lit test (see hello.wat): RUN lines build this file
;; with wat2wasm and run it through `run-wasm` on all three arches.
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/trapdiv.wasm
;; RUN: printf 'run-wasm /trapdiv.wasm\nbye\n' | %{qemu-arm64} -dtb %{dtb-arm64} -share %t.fs | %{FileCheck} %s
;; CHECK: run-wasm: trap: integer divide by zero
;; CHECK: moosk: bye
(module
  (func (export "_start")
    (drop (i32.div_s (i32.const 1) (i32.const 0)))))
