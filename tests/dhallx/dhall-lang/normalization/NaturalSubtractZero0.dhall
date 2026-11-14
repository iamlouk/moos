-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalSubtractZero0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Natural -> x}}
