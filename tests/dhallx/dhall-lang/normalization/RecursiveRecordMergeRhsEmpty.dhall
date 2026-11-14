-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordMergeRhsEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] a : Bool [}] -> x}}
