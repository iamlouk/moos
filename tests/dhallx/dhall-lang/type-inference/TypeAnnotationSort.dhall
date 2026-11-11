-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TypeAnnotationSortA.dhall | FileCheck %s

-- CHECK: {{Sort}}
