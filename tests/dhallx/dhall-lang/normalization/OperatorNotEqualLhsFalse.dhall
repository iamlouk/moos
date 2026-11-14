-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorNotEqualLhsFalseA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> x}}
