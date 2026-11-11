-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorOrRhsTrueA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> True}}
