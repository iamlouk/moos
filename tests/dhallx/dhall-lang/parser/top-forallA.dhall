-- RUN: %dhall --parse %lang/tests/parser/success/forallA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(a : Type\) -> forall \(b : Type\) -> a}}
