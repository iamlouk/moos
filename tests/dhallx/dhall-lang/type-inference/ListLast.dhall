-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListLastA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(a : Type\) -> List a -> Optional a}}
