-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorAndLhsTrueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> x}}
