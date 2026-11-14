-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Monoid/10A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(xs : List Text\) -> Text}}
