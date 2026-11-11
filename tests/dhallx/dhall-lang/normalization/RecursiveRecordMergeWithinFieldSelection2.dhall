-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordMergeWithinFieldSelection2A.dhall | FileCheck %s

-- CHECK: {{\\x : [{] b : Bool [}] -> x\.b}}
