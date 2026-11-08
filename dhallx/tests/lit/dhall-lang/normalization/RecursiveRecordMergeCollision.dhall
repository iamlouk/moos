-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordMergeCollisionA.dhall | FileCheck %s

-- CHECK: {{[{] x = [{] y = 2, z = 1 [}] [}]}}
