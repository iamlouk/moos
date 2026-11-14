-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalSubtractFromZeroA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Natural -> 0}}
