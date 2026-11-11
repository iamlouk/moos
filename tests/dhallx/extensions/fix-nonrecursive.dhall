-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: 5
fix (Natural -> Natural) (λ(self : Natural -> Natural) → λ(n : Natural) → n) 5
