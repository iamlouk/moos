-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordTypeMergeNoCollisionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : [{] a : Bool [}], y : [{] b : Natural [}] [}]}}
