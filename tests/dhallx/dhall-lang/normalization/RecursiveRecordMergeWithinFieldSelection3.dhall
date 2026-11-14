-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordMergeWithinFieldSelection3A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] c : Bool [}] -> \([{] a = 0 [}] ∧ x\)\.a}}
