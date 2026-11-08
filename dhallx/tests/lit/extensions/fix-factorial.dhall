-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: 120
fix (Natural -> Natural) (λ(self : Natural -> Natural) → λ(n : Natural) → if Natural/isZero n then 1 else n * self (Natural/subtract 1 n)) 5
