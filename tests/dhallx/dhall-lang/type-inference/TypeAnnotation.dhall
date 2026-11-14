-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TypeAnnotationA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
