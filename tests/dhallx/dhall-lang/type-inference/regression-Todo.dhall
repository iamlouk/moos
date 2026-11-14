-- RUN: %dhall --check %lang/tests/type-inference/success/regression/TodoA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(todo : forall \(a : Type\) -> a\) -> forall \(a : Type\) -> a}}
