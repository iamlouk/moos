-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListBuildA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall a : Type -> forall _ : \(forall list : Type -> forall cons : \(forall _ : a -> forall _ : list -> list\) -> forall nil : list -> list\) -> List a}}
