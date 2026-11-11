-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorAndLhsFalseA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> False}}
