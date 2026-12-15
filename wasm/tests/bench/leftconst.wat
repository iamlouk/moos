;; Left-const commutative ops only: every arith has the constant as its
;; LEFT operand (i32.const; local.get; op). Fusion candidate pattern.
(module
  (func (export "run") (param $n i32) (result i32)
    (local $acc i32) (local $i i32)
    (loop $l
      (local.set $acc (i32.add (i32.const 7) (local.get $acc)))
      (local.set $acc (i32.mul (i32.const 3) (local.get $acc)))
      (local.set $acc (i32.and (i32.const 0xff) (local.get $acc)))
      (local.set $acc (i32.xor (i32.const 0x5a) (local.get $acc)))
      (local.set $acc (i32.or (i32.const 0x10) (local.get $acc)))
      (local.set $i (i32.add (i32.const 1) (local.get $i)))
      (br_if $l (i32.lt_u (local.get $i) (local.get $n))))
    (local.get $acc)))
