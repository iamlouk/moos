-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListFoldEmptyA.dhall | FileCheck %s

-- CHECK: {{\\T : Type -> \\f : forall _ : T -> forall _ : Bool -> Bool -> True}}
