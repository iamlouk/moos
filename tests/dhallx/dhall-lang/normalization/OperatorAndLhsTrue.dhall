-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorAndLhsTrueA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
