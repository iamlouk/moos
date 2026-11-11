-- RUN: %dhall --check < %s | FileCheck %s
-- CHECK: Natural
fix (Natural -> Natural) (λ(self : Natural -> Natural) → λ(n : Natural) → n)
