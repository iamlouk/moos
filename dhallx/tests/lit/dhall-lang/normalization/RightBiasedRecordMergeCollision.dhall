-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedRecordMergeCollisionA.dhall | FileCheck %s

-- CHECK: {{[{] x = 2, y = 2 [}]}}
