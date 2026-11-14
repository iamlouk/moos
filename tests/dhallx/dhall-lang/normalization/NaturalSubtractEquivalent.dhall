-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalSubtractEquivalentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Natural -> 0}}
