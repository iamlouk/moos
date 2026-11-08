-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorNotEqualNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> \\y : Bool -> x != y}}
