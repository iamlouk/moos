-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedRecordMergeRhsEmptyA.dhall | FileCheck %s

-- CHECK: {{\\x : [{] a : Bool [}] -> x}}
