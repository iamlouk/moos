;; Store/load round-trip in a hot loop (memory path + window).
(module
  (memory 1)
  (func (export "run") (param $n i32) (result i32)
    (local $acc i32) (local $i i32)
    (loop $l
      (i32.store (i32.const 64) (i32.add (local.get $acc) (local.get $i)))
      (local.set $acc (i32.load (i32.const 64)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $i) (local.get $n))))
    (local.get $acc)))
