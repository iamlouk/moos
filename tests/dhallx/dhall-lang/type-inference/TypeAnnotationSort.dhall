-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TypeAnnotationSortA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Sort}}
