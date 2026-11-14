-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordTypeMergeRhsEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : Bool [}]}}
