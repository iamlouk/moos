-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorNotEqualLhsFalseA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
