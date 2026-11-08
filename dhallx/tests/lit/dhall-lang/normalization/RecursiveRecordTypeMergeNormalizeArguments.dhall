-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordTypeMergeNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{[{] a : Bool, b : Bool [}]}}
