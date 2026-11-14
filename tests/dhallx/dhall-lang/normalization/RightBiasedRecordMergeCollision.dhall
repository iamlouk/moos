-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedRecordMergeCollisionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = 2, y = 2 [}]}}
