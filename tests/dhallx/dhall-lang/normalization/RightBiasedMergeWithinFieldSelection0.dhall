-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedMergeWithinFieldSelection0A.dhall | FileCheck %s

-- CHECK: {{\\x : [{] a : Bool [}] -> 0}}
