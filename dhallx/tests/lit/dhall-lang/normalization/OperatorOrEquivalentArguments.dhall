-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorOrEquivalentArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
