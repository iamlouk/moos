-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TypeAnnotationFunctionA.dhall | FileCheck %s

-- CHECK: {{forall x : Bool -> Bool}}
