-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListBuildA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(a : Type\) -> \(forall \(list : Type\) -> forall \(cons : a -> list -> list\) -> forall \(nil : list\) -> list\) -> List a}}
