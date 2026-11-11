-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorEqualRhsTrueA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
