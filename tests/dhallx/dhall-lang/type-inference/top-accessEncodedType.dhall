-- RUN: %dhall --check %lang/tests/type-inference/success/accessEncodedTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(record : forall \(k : Kind\) -> forall \(makeRecord : forall \(x : Type\) -> forall \(y : Type -> Type\) -> k\) -> k\) -> Type}}
