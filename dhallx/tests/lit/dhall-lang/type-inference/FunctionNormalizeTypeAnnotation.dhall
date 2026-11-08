-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionNormalizeTypeAnnotationA.dhall | FileCheck %s

-- CHECK: {{forall x : Bool -> Bool}}
