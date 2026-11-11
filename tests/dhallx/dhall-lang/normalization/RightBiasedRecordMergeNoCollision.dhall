-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedRecordMergeNoCollisionA.dhall | FileCheck %s

-- CHECK: {{[{] a = 2, x = 1, y = 2 [}]}}
