-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorOrLhsFalseA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
