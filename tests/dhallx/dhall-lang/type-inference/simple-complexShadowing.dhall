-- RUN: %dhall --check %lang/tests/type-inference/success/simple/complexShadowingA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(x : Bool\) -> forall \(x : Natural\) -> Natural}}
