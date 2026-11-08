-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TypeAnnotationNormalizeA.dhall | FileCheck %s

-- CHECK: {{Bool}}
