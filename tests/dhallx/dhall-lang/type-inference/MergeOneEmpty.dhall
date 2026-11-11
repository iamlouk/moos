-- RUN: %dhall --check %lang/tests/type-inference/success/unit/MergeOneEmptyA.dhall | FileCheck %s

-- CHECK: {{Natural}}
