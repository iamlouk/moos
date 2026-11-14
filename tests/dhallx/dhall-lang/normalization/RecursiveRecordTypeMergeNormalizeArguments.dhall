-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordTypeMergeNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : Bool, b : Bool [}]}}
