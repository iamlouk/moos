-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListFoldA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(a : Type\) -> List a -> forall \(list : Type\) -> forall \(cons : a -> list -> list\) -> forall \(nil : list\) -> list}}
