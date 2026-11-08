-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorNotEqualEquivalentArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> False}}
