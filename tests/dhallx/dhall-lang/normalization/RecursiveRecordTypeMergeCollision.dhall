-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordTypeMergeCollisionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : [{] y : Natural, z : Bool [}] [}]}}
