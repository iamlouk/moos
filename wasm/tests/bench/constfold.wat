;; Two constants per binop: const; const; op — the compile-time fold
;; candidate (vs. push + immediate-op).
(module
  (func (export "run") (param $n i32) (result i32)
    (local $acc i32) (local $i i32)
    (loop $l
      (local.set $acc (i32.add (i32.const 7) (i32.const 11)))
      (local.set $acc (i32.xor (i32.const 0x5a) (i32.const 0x3c)))
      (local.set $acc (i32.mul (i32.const 3) (i32.const 5)))
      (local.set $acc (i32.add (local.get $acc) (i32.const 1)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $i) (local.get $n))))
    (local.get $acc)))
