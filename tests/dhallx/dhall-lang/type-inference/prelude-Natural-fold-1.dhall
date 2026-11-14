-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Natural/fold/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(zero : Natural\) -> Natural}}
