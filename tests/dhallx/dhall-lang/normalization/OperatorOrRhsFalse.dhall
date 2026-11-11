-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorOrRhsFalseA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
