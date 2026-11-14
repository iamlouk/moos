-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorEqualEquivalentArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> True}}
