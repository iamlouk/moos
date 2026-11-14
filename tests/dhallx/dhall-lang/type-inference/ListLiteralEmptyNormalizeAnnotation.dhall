-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListLiteralEmptyNormalizeAnnotationA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List Bool}}
