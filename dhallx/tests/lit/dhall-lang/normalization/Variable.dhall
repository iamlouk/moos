-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/VariableA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
