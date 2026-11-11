-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/MergeNoneA.dhall | FileCheck %s

-- CHECK: {{False}}
