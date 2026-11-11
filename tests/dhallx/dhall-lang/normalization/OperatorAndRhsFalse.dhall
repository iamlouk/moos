-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorAndRhsFalseA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> False}}
