-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TypeAnnotationA.dhall | FileCheck %s

-- CHECK: {{Bool}}
