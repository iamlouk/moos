-- RUN: %dhall %s | FileCheck %s

{ a = Natural/subtract 3 5
, b = Natural/even 4
, c = List/length Natural [1, 2, 3]
, d = List/head Natural [1, 2]
, e = List/indexed Natural [10]
, f = Natural/isZero 0
, g = Double/show 1.2
}
-- CHECK: a: 2
-- CHECK-NEXT: b: true
-- CHECK-NEXT: c: 3
-- CHECK-NEXT: d: 1
-- CHECK-NEXT: e:
-- CHECK-NEXT: - index: 0
-- CHECK-NEXT:   value: 10
-- CHECK-NEXT: f: true
-- CHECK-NEXT: g: '1.2'
