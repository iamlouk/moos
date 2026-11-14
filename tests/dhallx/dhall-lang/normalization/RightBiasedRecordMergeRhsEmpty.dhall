-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedRecordMergeRhsEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] a : Bool [}] -> x}}
