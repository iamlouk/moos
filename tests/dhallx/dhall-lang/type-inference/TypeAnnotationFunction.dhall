-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TypeAnnotationFunctionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(x : Bool\) -> Bool}}
