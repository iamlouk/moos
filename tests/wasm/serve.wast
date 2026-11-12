;; serve-protocol smoke fixture: arithmetic, control flow, memory,
;; globals, floats (incl. NaN canonicalization) and traps.
(module
  (type $t (func (result i32)))
  (func (export "add") (param i32 i32) (result i32)
    (i32.add (local.get 0) (local.get 1)))
  (func (export "fib") (param i32) (result i32)
    (if (result i32) (i32.lt_s (local.get 0) (i32.const 2))
      (then (local.get 0))
      (else
        (i32.add
          (call 1 (i32.sub (local.get 0) (i32.const 1)))
          (call 1 (i32.sub (local.get 0) (i32.const 2)))))))
  (func (export "div") (param i32 i32) (result i32)
    (i32.div_s (local.get 0) (local.get 1)))
  (func (export "sqrt") (param f64) (result f64)
    (f64.sqrt (local.get 0)))
  (func (export "nan-add") (param f32) (result f32)
    (f32.add (local.get 0) (f32.const 1.0)))
  (memory (export "mem") 1)
  (func (export "store-load") (param i32 i32) (result i32)
    (i32.store (i32.const 16) (local.get 1))
    (i32.load (i32.add (local.get 0) (i32.const 16))))
  (func (export "oob") (param i32) (result i32)
    (i32.load (local.get 0)))
  (global (export "g") (mut i32) (i32.const 42))
  (table 4 funcref)
  (elem (i32.const 0) $f $h)
  (func $f (result i32) (i32.const 7))
  (func $h (result i32) (i32.const 9))
  (func (export "call-ind") (param i32) (result i32)
    (call_indirect (type $t) (local.get 0)))
  ;; regression: a br after an if-end must hit the enclosing label on BOTH
  ;; paths (the if's ctrl frame must be popped even when End is skipped via
  ;; else_pc / the then-branch jmp)
  (func (export "br-after-if") (param i32) (result i32)
    (block $b
      local.get 0
      if
        nop
      end
      i32.const 7
      br 1)
    i32.const 9)
  (func (export "br-after-if-else") (param i32) (result i32)
    (block $b
      local.get 0
      if
        nop
      else
        nop
      end
      i32.const 7
      br 1)
    i32.const 9)
)
(assert_return (invoke "add" (i32.const 40) (i32.const 2)) (i32.const 42))
(assert_return (invoke "fib" (i32.const 10)) (i32.const 55))
(assert_return (invoke "div" (i32.const 7) (i32.const 2)) (i32.const 3))
(assert_trap (invoke "div" (i32.const 1) (i32.const 0)) "integer divide by zero")
(assert_return (invoke "sqrt" (f64.const 16)) (f64.const 4))
(assert_return (invoke "nan-add" (f32.const nan)) (f32.const nan:canonical))
(assert_return (invoke "store-load" (i32.const 0) (i32.const 12345)) (i32.const 12345))
(assert_trap (invoke "oob" (i32.const 65536)) "out of bounds memory access")
(assert_return (get "g") (i32.const 42))
(assert_return (get "g") (i32.const 42))
(assert_return (invoke "call-ind" (i32.const 0)) (i32.const 7))
(assert_return (invoke "call-ind" (i32.const 1)) (i32.const 9))
(assert_trap (invoke "call-ind" (i32.const 3)) "uninitialized element")
(assert_trap (invoke "call-ind" (i32.const 100)) "undefined element")
(assert_return (invoke "br-after-if" (i32.const 0)) (i32.const 7))
(assert_return (invoke "br-after-if" (i32.const 1)) (i32.const 7))
(assert_return (invoke "br-after-if-else" (i32.const 0)) (i32.const 7))
(assert_return (invoke "br-after-if-else" (i32.const 1)) (i32.const 7))
