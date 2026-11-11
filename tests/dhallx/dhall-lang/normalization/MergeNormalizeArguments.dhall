-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/MergeNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : [{] a : Bool [}] -> \\y : <a> -> merge x y}}
