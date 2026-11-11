-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedMergeWithinFieldSelection1A.dhall | FileCheck %s

-- CHECK: {{\\x : [{] b : Bool [}] -> x\.b}}
