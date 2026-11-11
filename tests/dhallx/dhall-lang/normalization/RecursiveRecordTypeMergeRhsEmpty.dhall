-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordTypeMergeRhsEmptyA.dhall | FileCheck %s

-- CHECK: {{[{] a : Bool [}]}}
