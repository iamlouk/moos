;; Native-FP JIT coverage (R3b-3): float arithmetic, min/max NaN + zero
;; semantics, rounding ops, float select, trapping + saturating conversions,
;; reinterprets, promote/demote. Runs under both backends (see fp.test).
(module
  (func (export "f32.add") (param f32 f32) (result f32) (f32.add (local.get 0) (local.get 1)))
  (func (export "f64.div") (param f64 f64) (result f64) (f64.div (local.get 0) (local.get 1)))
  (func (export "f32.min") (param f32 f32) (result f32) (f32.min (local.get 0) (local.get 1)))
  (func (export "f64.max") (param f64 f64) (result f64) (f64.max (local.get 0) (local.get 1)))
  (func (export "f32.sqrt") (param f32) (result f32) (f32.sqrt (local.get 0)))
  (func (export "f64.nearest") (param f64) (result f64) (f64.nearest (local.get 0)))
  (func (export "f32.ceil") (param f32) (result f32) (f32.ceil (local.get 0)))
  (func (export "f64.floor") (param f64) (result f64) (f64.floor (local.get 0)))
  (func (export "f32.trunc") (param f32) (result f32) (f32.trunc (local.get 0)))
  (func (export "f64.abs") (param f64) (result f64) (f64.abs (local.get 0)))
  (func (export "f32.neg") (param f32) (result f32) (f32.neg (local.get 0)))
  (func (export "f32.copysign") (param f32 f32) (result f32) (f32.copysign (local.get 0) (local.get 1)))
  (func (export "f32.le") (param f32 f32) (result i32) (f32.le (local.get 0) (local.get 1)))
  (func (export "f64.eq") (param f64 f64) (result i32) (f64.eq (local.get 0) (local.get 1)))
  (func (export "f64.lt") (param f64 f64) (result i32) (f64.lt (local.get 0) (local.get 1)))
  (func (export "select.f64") (param f64 f64 i32) (result f64)
    (select (local.get 0) (local.get 1) (local.get 2)))
  (func (export "i32.trunc_f32_s") (param f32) (result i32) (i32.trunc_f32_s (local.get 0)))
  (func (export "i64.trunc_f64_u") (param f64) (result i64) (i64.trunc_f64_u (local.get 0)))
  (func (export "i32.trunc_sat_f64_s") (param f64) (result i32) (i32.trunc_sat_f64_s (local.get 0)))
  (func (export "i64.trunc_sat_f32_u") (param f32) (result i64) (i64.trunc_sat_f32_u (local.get 0)))
  (func (export "f64.convert_i64_s") (param i64) (result f64) (f64.convert_i64_s (local.get 0)))
  (func (export "f32.convert_i32_u") (param i32) (result f32) (f32.convert_i32_u (local.get 0)))
  (func (export "f32.demote_f64") (param f64) (result f32) (f32.demote_f64 (local.get 0)))
  (func (export "f64.promote_f32") (param f32) (result f64) (f64.promote_f32 (local.get 0)))
  (func (export "i32.reinterpret_f32") (param f32) (result i32) (i32.reinterpret_f32 (local.get 0)))
  (func (export "f64.reinterpret_i64") (param i64) (result f64) (f64.reinterpret_i64 (local.get 0)))
)

;; arithmetic
(assert_return (invoke "f32.add" (f32.const 1.5) (f32.const 2.25)) (f32.const 3.75))
(assert_return (invoke "f64.div" (f64.const 1) (f64.const 3)) (f64.const 0x1.5555555555555p-2))
(assert_return (invoke "f32.add" (f32.const nan) (f32.const 1)) (f32.const nan:canonical))
(assert_return (invoke "f64.div" (f64.const 0) (f64.const 0)) (f64.const nan:canonical))

;; min/max: NaN -> NaN, min(+0,-0) = -0, max(+0,-0) = +0
(assert_return (invoke "f32.min" (f32.const nan) (f32.const 1)) (f32.const nan:canonical))
(assert_return (invoke "f32.min" (f32.const 1) (f32.const nan)) (f32.const nan:canonical))
(assert_return (invoke "f64.max" (f64.const nan) (f64.const -2)) (f64.const nan:canonical))
(assert_return (invoke "f32.min" (f32.const 0) (f32.const -0)) (f32.const -0))
(assert_return (invoke "f64.max" (f64.const 0) (f64.const -0)) (f64.const 0))
(assert_return (invoke "f32.min" (f32.const -3) (f32.const 2)) (f32.const -3))
(assert_return (invoke "f64.max" (f64.const -3) (f64.const 2)) (f64.const 2))

;; rounding + unary
(assert_return (invoke "f32.sqrt" (f32.const 16)) (f32.const 4))
(assert_return (invoke "f32.sqrt" (f32.const -1)) (f32.const nan:canonical))
(assert_return (invoke "f64.nearest" (f64.const 2.5)) (f64.const 2))
(assert_return (invoke "f64.nearest" (f64.const 3.5)) (f64.const 4))
(assert_return (invoke "f32.ceil" (f32.const -1.5)) (f32.const -1))
(assert_return (invoke "f64.floor" (f64.const 1.9)) (f64.const 1))
(assert_return (invoke "f32.trunc" (f32.const -1.9)) (f32.const -1))
(assert_return (invoke "f64.abs" (f64.const -2.5)) (f64.const 2.5))
(assert_return (invoke "f32.neg" (f32.const 2.5)) (f32.const -2.5))
(assert_return (invoke "f32.copysign" (f32.const 3) (f32.const -1)) (f32.const -3))
(assert_return (invoke "f32.copysign" (f32.const -3) (f32.const 1)) (f32.const 3))

;; relations (NaN: le/lt false, eq false)
(assert_return (invoke "f32.le" (f32.const 1) (f32.const 1)) (i32.const 1))
(assert_return (invoke "f32.le" (f32.const nan) (f32.const 1)) (i32.const 0))
(assert_return (invoke "f64.lt" (f64.const 1) (f64.const 2)) (i32.const 1))
(assert_return (invoke "f64.lt" (f64.const nan) (f64.const 2)) (i32.const 0))
(assert_return (invoke "f64.eq" (f64.const nan) (f64.const nan)) (i32.const 0))
(assert_return (invoke "f64.eq" (f64.const 1) (f64.const 1)) (i32.const 1))

;; float select
(assert_return (invoke "select.f64" (f64.const 1.5) (f64.const 2.5) (i32.const 1)) (f64.const 1.5))
(assert_return (invoke "select.f64" (f64.const 1.5) (f64.const 2.5) (i32.const 0)) (f64.const 2.5))

;; trapping conversions
(assert_return (invoke "i32.trunc_f32_s" (f32.const -42.9)) (i32.const -42))
(assert_return (invoke "i64.trunc_f64_u" (f64.const 1e10)) (i64.const 10000000000))
(assert_trap (invoke "i32.trunc_f32_s" (f32.const nan)) "invalid conversion to integer")
(assert_trap (invoke "i32.trunc_f32_s" (f32.const 2147483648.0)) "integer overflow")
(assert_trap (invoke "i64.trunc_f64_u" (f64.const -1)) "integer overflow")
(assert_trap (invoke "i64.trunc_f64_u" (f64.const nan)) "invalid conversion to integer")

;; saturating conversions
(assert_return (invoke "i32.trunc_sat_f64_s" (f64.const nan)) (i32.const 0))
(assert_return (invoke "i32.trunc_sat_f64_s" (f64.const 1e30)) (i32.const 2147483647))
(assert_return (invoke "i32.trunc_sat_f64_s" (f64.const -1e30)) (i32.const -2147483648))
(assert_return (invoke "i64.trunc_sat_f32_u" (f32.const 1e30)) (i64.const 18446744073709551615))

;; int -> float, promote/demote, reinterpret
(assert_return (invoke "f64.convert_i64_s" (i64.const -3)) (f64.const -3))
(assert_return (invoke "f32.convert_i32_u" (i32.const -1)) (f32.const 4294967296.0))
(assert_return (invoke "f32.demote_f64" (f64.const 1.5)) (f32.const 1.5))
(assert_return (invoke "f64.promote_f32" (f32.const 0.5)) (f64.const 0.5))
(assert_return (invoke "i32.reinterpret_f32" (f32.const 1)) (i32.const 1065353216))
(assert_return (invoke "f64.reinterpret_i64" (i64.const 4607182418800017408)) (f64.const 1))
