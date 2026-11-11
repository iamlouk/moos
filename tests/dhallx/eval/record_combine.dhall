-- RUN: %dhall %s | FileCheck %s

{ a = 1 } ∧ { b = 2 }
-- CHECK: a: 1
-- CHECK-NEXT: b: 2
