-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/MergeSomeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{True}}
