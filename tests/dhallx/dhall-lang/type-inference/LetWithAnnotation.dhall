-- RUN: %dhall --check %lang/tests/type-inference/success/unit/LetWithAnnotationA.dhall | FileCheck %s

-- CHECK: {{Bool}}
