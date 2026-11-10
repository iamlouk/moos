;; Fixture for cli.test: exports covering every protocol value type
;; (invoke result formatting + arg parsing) plus a mutable global.
(module
  (import "wasi_snapshot_preview1" "proc_exit" (func $exit (param i32)))
  (memory (export "mem") 1)
  (func (export "i") (result i32) (i32.const -1))
  (func (export "l") (result i64) (i64.const -2))
  (func (export "f") (result f32) (f32.const -2.5))
  (func (export "d") (result f64) (f64.const 1.5))
  (func (export "fr") (result funcref) (ref.null func))
  (func (export "er") (result externref) (ref.null extern))
  (func (export "af") (param f32) (result f32) (local.get 0))
  (func (export "ad") (param f64) (result f64) (local.get 0))
  (func (export "ai") (param i32 i64) (result i64) (local.get 1))
  (global (export "g") (mut i64) (i64.const 7))
  (func (export "bye") (call $exit (i32.const 7)))
)
