-- RUN: %dhall --check %lang/tests/type-inference/success/unit/MergeOneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
