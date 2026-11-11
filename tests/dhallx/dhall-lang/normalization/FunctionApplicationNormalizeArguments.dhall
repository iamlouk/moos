-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/FunctionApplicationNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\f : forall _ : Bool -> Natural -> \\x : Bool -> f x}}
