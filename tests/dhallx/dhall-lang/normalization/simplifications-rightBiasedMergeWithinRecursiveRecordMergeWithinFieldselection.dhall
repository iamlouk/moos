-- RUN: %dhall --normalize %lang/tests/normalization/success/simplifications/rightBiasedMergeWithinRecursiveRecordMergeWithinFieldselectionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] a : [{][}] [}] -> 0}}
