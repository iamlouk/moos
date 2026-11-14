-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedMergeEquivalentArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] a : Bool [}] -> x}}
