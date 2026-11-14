-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedMergeWithinFieldSelection1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] b : Bool [}] -> x\.b}}
