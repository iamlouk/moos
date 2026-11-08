-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorOrLhsTrueA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> True}}
