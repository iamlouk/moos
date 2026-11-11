-- RUN: %dhall --check %lang/tests/type-inference/success/unit/MergeSomeA.dhall | FileCheck %s

-- CHECK: {{Bool}}
