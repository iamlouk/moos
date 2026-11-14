-- RUN: %dhall --check %lang/tests/type-inference/success/unit/MergeOneWithAnnotation0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
