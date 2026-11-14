-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorNotEqualNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> \\y : Bool -> x != y}}
