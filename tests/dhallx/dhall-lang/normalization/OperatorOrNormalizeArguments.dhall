-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorOrNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> \\y : Bool -> x \|\| y}}
