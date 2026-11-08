-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedRecordMergeNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : [{] a : Bool [}] -> \\y : [{] a : Bool [}] -> x // y}}
