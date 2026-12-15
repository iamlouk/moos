;; Plain local-churn loop without constants (baseline for window traffic).
(module
  (func (export "run") (param $n i32) (result i32)
    (local $acc i32) (local $i i32)
    (local.set $i (local.get $n))
    (loop $l
      (local.set $acc (i32.add (local.get $acc) (local.get $i)))
      (local.set $i (i32.sub (local.get $i) (i32.const 1)))
      (br_if $l (i32.gt_u (local.get $i) (i32.const 0))))
    (local.get $acc)))
