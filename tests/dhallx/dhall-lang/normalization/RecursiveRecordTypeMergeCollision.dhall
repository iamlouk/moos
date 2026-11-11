-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordTypeMergeCollisionA.dhall | FileCheck %s

-- CHECK: {{[{] x : [{] y : Natural, z : Bool [}] [}]}}
