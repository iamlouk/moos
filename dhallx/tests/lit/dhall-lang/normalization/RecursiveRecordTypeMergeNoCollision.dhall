-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordTypeMergeNoCollisionA.dhall | FileCheck %s

-- CHECK: {{[{] x : [{] a : Bool [}], y : [{] b : Natural [}] [}]}}
