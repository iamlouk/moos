-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/List/fold/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(nil : Natural\) -> Natural}}
