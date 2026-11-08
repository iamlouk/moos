-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorEqualLhsTrueA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
