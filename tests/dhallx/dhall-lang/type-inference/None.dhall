-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NoneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(A : Type\) -> Optional A}}
