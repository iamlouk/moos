-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedMergeWithinFieldSelection3A.dhall | FileCheck %s

-- CHECK: {{\\x : [{] a : Bool [}] -> \([{] a = 0 [}] // x\)\.a}}
