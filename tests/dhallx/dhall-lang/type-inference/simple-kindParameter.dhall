-- RUN: %dhall --check %lang/tests/type-inference/success/simple/kindParameterA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(k : Kind\) -> forall \(a : k -> k -> Type\) -> forall \(x : k\) -> k -> Type}}
