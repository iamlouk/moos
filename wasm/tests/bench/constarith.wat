;; Mixed const-position integer arith in a hot loop: right-const ops
;; (local.get; i32.const; op — already fused), left-const commutative ops
;; (i32.const; local.get; op — the fusion candidate), shifts by const.
(module
  (func (export "run") (param $n i32) (result i32)
    (local $acc i32) (local $i i32)
    (loop $l
      (local.set $acc (i32.add (local.get $acc) (i32.const 7)))
      (local.set $acc (i32.mul (i32.const 3) (local.get $acc)))
      (local.set $acc (i32.xor (i32.const 0x5a) (local.get $acc)))
      (local.set $acc (i32.sub (local.get $acc) (i32.const 2)))
      (local.set $acc (i32.add (i32.shl (local.get $acc) (i32.const 3))
                               (i32.const 11)))
      (local.set $acc (i32.or (i32.const 0x1000) (local.get $acc)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $i) (local.get $n))))
    (local.get $acc)))
