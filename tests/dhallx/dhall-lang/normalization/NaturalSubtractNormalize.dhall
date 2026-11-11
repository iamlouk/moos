-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalSubtractNormalizeA.dhall | FileCheck %s

-- CHECK: {{\\x : Natural -> \\y : Natural -> Natural/subtract x 30}}
