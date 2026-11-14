-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorOrLhsFalseA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> x}}
