-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/MergeWithTypeNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : [{] a : Bool [}] -> \\y : <a> -> merge x y : Bool}}
