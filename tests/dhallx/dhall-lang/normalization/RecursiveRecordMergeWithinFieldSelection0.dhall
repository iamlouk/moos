-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordMergeWithinFieldSelection0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] c : Bool [}] -> \(x ∧ [{] a = 0 [}]\)\.a}}
