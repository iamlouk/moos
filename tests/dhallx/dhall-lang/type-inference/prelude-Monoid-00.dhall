-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Monoid/00A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(xs : List Bool\) -> Bool}}
