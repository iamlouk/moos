-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalSubtractZero0A.dhall | FileCheck %s

-- CHECK: {{\\x : Natural -> x}}
