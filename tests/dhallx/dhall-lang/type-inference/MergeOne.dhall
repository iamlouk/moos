-- RUN: %dhall --check %lang/tests/type-inference/success/unit/MergeOneA.dhall | FileCheck %s

-- CHECK: {{Bool}}
