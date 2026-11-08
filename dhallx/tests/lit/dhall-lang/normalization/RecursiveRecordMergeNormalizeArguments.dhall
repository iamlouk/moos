-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordMergeNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : [{] a : Bool [}] -> \\y : [{] b : Bool [}] -> x ∧ y}}
