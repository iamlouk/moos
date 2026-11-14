-- RUN: %dhall --check %lang/tests/type-inference/success/unit/MergeOneEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
