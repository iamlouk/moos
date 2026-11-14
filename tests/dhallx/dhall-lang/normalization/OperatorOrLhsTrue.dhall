-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorOrLhsTrueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> True}}
