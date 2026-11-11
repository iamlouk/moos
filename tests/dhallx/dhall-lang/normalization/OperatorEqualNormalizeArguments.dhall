-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorEqualNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> \\y : Bool -> x == y}}
