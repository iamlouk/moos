-- RUN: %dhall --check %lang/tests/type-inference/success/unit/MergeEmptyAlternativeA.dhall | FileCheck %s

-- CHECK: {{Natural}}
