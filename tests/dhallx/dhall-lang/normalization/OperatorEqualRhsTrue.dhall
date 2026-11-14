-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorEqualRhsTrueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> x}}
