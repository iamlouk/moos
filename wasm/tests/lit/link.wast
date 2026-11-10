;; Re-exporting an IMPORTED func through register+link.
;; $B imports "A"."f" and re-exports it as "g", so $B's export "g" has
;; funcidx 0 which is < $B's imported-func count. Resolving "B"."g" when
;; loading $C must use the module-wide type index (not e.idx - n_imported),
;; i.e. cover the resolve_func_import underflow fix.
(module $A
  (func (export "f") (result i32) (i32.const 42)))
(register "A" $A)
(module $B
  (import "A" "f" (func $f (result i32)))
  (export "g" (func $f)))
(register "B" $B)
(module $C
  (import "B" "g" (func $g (result i32)))
  (func (export "run") (result i32) (call $g)))
(assert_return (invoke $C "run") (i32.const 42))
