-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorAndEquivalentArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
