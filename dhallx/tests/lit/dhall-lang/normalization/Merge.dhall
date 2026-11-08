-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/MergeA.dhall | FileCheck %s

-- CHECK: {{\\T : Type -> \\f : forall _ : T -> Bool -> \\x : T -> f x}}
