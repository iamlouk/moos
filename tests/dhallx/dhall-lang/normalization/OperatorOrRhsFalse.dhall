-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorOrRhsFalseA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> x}}
