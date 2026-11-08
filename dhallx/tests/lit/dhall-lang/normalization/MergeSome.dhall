-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/MergeSomeA.dhall | FileCheck %s

-- CHECK: {{True}}
