-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordTypeMergeDeepA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : [{] b : [{] x : Bool, y : Bool [}] [}] [}]}}
