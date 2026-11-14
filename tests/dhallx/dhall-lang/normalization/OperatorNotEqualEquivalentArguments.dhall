-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorNotEqualEquivalentArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> False}}
