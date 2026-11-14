-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorNotEqualRhsFalseA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> x}}
