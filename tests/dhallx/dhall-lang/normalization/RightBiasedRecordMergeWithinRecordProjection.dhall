-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedRecordMergeWithinRecordProjectionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] c : Natural [}] -> x\.[{] c [}] // [{] a = 1 [}]}}
