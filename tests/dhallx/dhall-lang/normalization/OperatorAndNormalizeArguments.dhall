-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorAndNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> \\y : Bool -> x && y}}
