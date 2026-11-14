-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/List/fold/2A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(list : Type\) -> forall \(cons : Natural -> list -> list\) -> forall \(nil : list\) -> list}}
