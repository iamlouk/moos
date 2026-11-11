-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordTypeMergeDeepA.dhall | FileCheck %s

-- CHECK: {{[{] a : [{] b : [{] x : Bool, y : Bool [}] [}] [}]}}
