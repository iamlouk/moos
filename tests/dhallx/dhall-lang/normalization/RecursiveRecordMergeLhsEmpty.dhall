-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordMergeLhsEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] a : Bool [}] -> x}}
