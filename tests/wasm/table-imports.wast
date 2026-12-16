;; Table/memory/global imports alias the source's object (spec linking):
;; sharing, cross-instance call_indirect, limits matching on the export's
;; current size, declarative elem drop.

;; spectest table: shared, declared 10..20
(module $s1
  (import "spectest" "table" (table 10 20 funcref))
  (func (export "size") (result i32) (table.size))
  (func (export "grow") (param i32) (result i32)
    (table.grow (ref.null func) (local.get 0))))
(assert_return (invoke $s1 "size") (i32.const 10))
(assert_return (invoke $s1 "grow" (i32.const 5)) (i32.const 10))
(assert_return (invoke $s1 "grow" (i32.const 6)) (i32.const -1)) ;; max 20
;; a second importer aliases the same (grown) table
(module $s2
  (import "spectest" "table" (table 15 20 funcref))
  (func (export "size") (result i32) (table.size)))
(assert_return (invoke $s2 "size") (i32.const 15))

;; registered table: elem segment of $m2 lands in $m1's shared table, so
;; $m1's call_indirect runs $m2's func
(module $m1
  (table (export "t") 10 funcref)
  (func (export "call") (param i32) (result i32)
    (call_indirect (result i32) (local.get 0))))
(register "m1" $m1)
(module $m2
  (import "m1" "t" (table 10 funcref))
  (func $f (result i32) (i32.const 77))
  (elem (i32.const 3) $f))
(assert_return (invoke $m1 "call" (i32.const 3)) (i32.const 77))
(assert_trap (invoke $m1 "call" (i32.const 4)) "uninitialized element")
(assert_trap (invoke $m1 "call" (i32.const 10)) "undefined element")

;; table.set through an import, called back through the other side
(module $t1
  (table (export "t") 4 funcref)
  (func $f (result i32) (i32.const 8))
  (elem declare func $f)
  (func (export "set0") (table.set 0 (i32.const 0) (ref.func $f)))
  (func (export "call0") (result i32)
    (call_indirect (result i32) (i32.const 0))))
(register "t1" $t1)
(module $t2
  (import "t1" "t" (table 4 funcref))
  (func (export "call0") (result i32)
    (call_indirect (result i32) (i32.const 0))))
(assert_return (invoke $t1 "set0"))
(assert_return (invoke $t2 "call0") (i32.const 8))

;; import limits match against the export's CURRENT size (grown to 3)
(module $g1
  (table (export "t") 2 4 funcref)
  (func (export "grow") (result i32) (table.grow (ref.null func) (i32.const 1)))
  (func (export "size") (result i32) (table.size)))
(register "g1" $g1)
(assert_return (invoke $g1 "grow") (i32.const 2))
(module $g2
  (import "g1" "t" (table 3 funcref))
  (func (export "size") (result i32) (table.size)))
(assert_return (invoke $g2 "size") (i32.const 3))

;; funcref from an imported global keeps its origin instance in elem exprs
(module $src
  (func (result i32) (i32.const 42))
  (global (export "f") funcref (ref.func 0)))
(register "src" $src)
(module
  (import "src" "f" (global funcref))
  (table 10 funcref)
  (elem (i32.const 0) funcref (global.get 0))
  (func (export "call") (result i32)
    (call_indirect (result i32) (i32.const 0))))
(assert_return (invoke "call") (i32.const 42))

;; memory import aliases the source memory, grows included
(module $mem1
  (memory (export "m") 1 2)
  (func (export "store") (param i32) (i32.store (i32.const 0) (local.get 0)))
  (func (export "grow") (result i32) (memory.grow (i32.const 1))))
(register "mem1" $mem1)
(module $mem2
  (import "mem1" "m" (memory 1 2))
  (func (export "load") (result i32) (i32.load (i32.const 0)))
  (func (export "size") (result i32) (memory.size)))
(assert_return (invoke $mem1 "store" (i32.const 1234)))
(assert_return (invoke $mem2 "load") (i32.const 1234))
(assert_return (invoke $mem2 "size") (i32.const 1))
(assert_return (invoke $mem1 "grow") (i32.const 1))
(assert_return (invoke $mem2 "size") (i32.const 2))
(assert_return (invoke $mem1 "grow") (i32.const -1)) ;; max 2 reached

;; mutable global import aliases the source global
(module $gg1
  (global (export "g") (mut i32) (i32.const 5))
  (func (export "set") (param i32) (global.set 0 (local.get 0))))
(register "gg1" $gg1)
(module $gg2
  (global $g (import "gg1" "g") (mut i32))
  (export "g2" (global $g))
  (func (export "get") (result i32) (global.get $g)))
(assert_return (invoke $gg2 "get") (i32.const 5))
(assert_return (invoke $gg1 "set" (i32.const 99)))
(assert_return (invoke $gg2 "get") (i32.const 99))
(assert_return (get $gg2 "g2") (i32.const 99))

;; declarative elem segments are dropped at instantiation
(module
  (table 1 funcref)
  (func $f)
  (elem $d declare func $f)
  (func (export "init")
    (table.init $d (i32.const 0) (i32.const 0) (i32.const 1))))
(assert_trap (invoke "init") "out of bounds table access")
