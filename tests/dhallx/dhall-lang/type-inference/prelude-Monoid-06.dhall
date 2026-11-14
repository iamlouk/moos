-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Monoid/06A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(xs : List Natural\) -> Natural}}
