-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListLiteralEmptyNormalizeAnnotationA.dhall | FileCheck %s

-- CHECK: {{List Bool}}
