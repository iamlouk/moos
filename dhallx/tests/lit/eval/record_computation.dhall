-- RUN: %dhall %s | FileCheck %s

{ a = 1 + 1, b = "x" ++ "y", c = if True then 1 else 2 }
-- CHECK: a: 2
-- CHECK-NEXT: b: xy
-- CHECK-NEXT: c: 1
