-- RUN: %dhall --normalize %lang/tests/normalization/success/simplifications/rightBiasedMergeWithinRecordProjectionWithinFieldSelection1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] a : Bool, b : Bool [}] -> x\.a}}
