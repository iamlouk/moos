-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorEqualEquivalentArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> True}}
