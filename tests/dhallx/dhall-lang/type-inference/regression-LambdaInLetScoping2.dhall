-- RUN: %dhall --check %lang/tests/type-inference/success/regression/LambdaInLetScoping2A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(T : Type\) -> forall \(x : T\) -> T}}
