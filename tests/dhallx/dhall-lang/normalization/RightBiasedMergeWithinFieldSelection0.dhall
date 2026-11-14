-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedMergeWithinFieldSelection0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] a : Bool [}] -> 0}}
