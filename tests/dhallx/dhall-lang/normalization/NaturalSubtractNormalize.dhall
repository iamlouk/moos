-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalSubtractNormalizeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Natural -> \\y : Natural -> Natural/subtract x 30}}
