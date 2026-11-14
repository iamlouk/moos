-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Monoid/04A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(a : Type\) -> forall \(xss : List \(List a\)\) -> List a}}
