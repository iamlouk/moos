-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordMergeWithinFieldSelection0A.dhall | FileCheck %s

-- CHECK: {{\\x : [{] c : Bool [}] -> \(x ∧ [{] a = 0 [}]\)\.a}}
