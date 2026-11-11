-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorAndRhsTrueA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
