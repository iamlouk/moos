-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorAndNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> \\y : Bool -> x && y}}
