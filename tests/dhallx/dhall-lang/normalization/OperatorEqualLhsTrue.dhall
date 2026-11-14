-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorEqualLhsTrueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> x}}
