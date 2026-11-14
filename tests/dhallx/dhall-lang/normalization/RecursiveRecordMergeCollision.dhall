-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordMergeCollisionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = [{] y = 2, z = 1 [}] [}]}}
