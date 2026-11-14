-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorOrEquivalentArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> x}}
