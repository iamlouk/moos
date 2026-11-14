-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorAndEquivalentArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> x}}
