-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedRecordMergeNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] a : Bool [}] -> \\y : [{] a : Bool [}] -> x // y}}
