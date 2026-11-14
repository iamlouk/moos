-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Monoid/05A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(a : Type\) -> forall \(kvss : List \(List [{] index : Natural, value : a [}]\)\) -> List [{] index : Natural, value : a [}]}}
