-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorEqualNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> \\y : Bool -> x == y}}
