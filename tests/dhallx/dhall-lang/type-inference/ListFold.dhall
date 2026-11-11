-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListFoldA.dhall | FileCheck %s

-- CHECK: {{forall a : Type -> forall _ : List a -> forall list : Type -> forall _ : forall _ : a -> forall _ : list -> list -> forall _ : list -> list}}
