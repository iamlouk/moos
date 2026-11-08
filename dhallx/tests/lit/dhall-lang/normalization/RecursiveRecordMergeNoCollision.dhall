-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordMergeNoCollisionA.dhall | FileCheck %s

-- CHECK: {{[{] x\.a = 1, y\.b = 2 [}]}}
