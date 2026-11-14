-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/MergeNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] a : Bool [}] -> \\y : <a> -> merge x y}}
