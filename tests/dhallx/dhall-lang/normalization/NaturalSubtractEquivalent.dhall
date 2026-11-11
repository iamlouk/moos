-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalSubtractEquivalentA.dhall | FileCheck %s

-- CHECK: {{\\x : Natural -> 0}}
