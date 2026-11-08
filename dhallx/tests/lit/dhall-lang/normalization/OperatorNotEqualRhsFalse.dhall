-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorNotEqualRhsFalseA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
