-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordMergeRhsEmptyA.dhall | FileCheck %s

-- CHECK: {{\\x : [{] a : Bool [}] -> x}}
