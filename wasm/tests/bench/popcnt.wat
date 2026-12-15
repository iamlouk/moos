;; popcnt-heavy loop (popcnt is interp-slow-path in the JIT today).
(module
  (func (export "run") (param $n i32) (result i32)
    (local $acc i32) (local $i i32)
    (loop $l
      (local.set $acc (i32.popcnt (i32.xor (local.get $acc) (local.get $i))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $i) (local.get $n))))
    (local.get $acc)))
