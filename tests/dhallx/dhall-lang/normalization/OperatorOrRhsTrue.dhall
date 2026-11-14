-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorOrRhsTrueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> True}}
