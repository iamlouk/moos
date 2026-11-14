-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedMergeWithinFieldSelection2A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] b : Bool [}] -> \\y : Bool -> x\.b}}
