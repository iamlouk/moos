-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Monoid/09A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(a : Type\) -> forall \(xs : List \(Optional a\)\) -> Optional a}}
