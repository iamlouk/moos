-- RUN: %dhall --check %lang/tests/type-inference/success/unit/MergeNoneA.dhall | FileCheck %s

-- CHECK: {{Bool}}
