-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordMergeLhsEmptyA.dhall | FileCheck %s

-- CHECK: {{\\x : [{] a : Bool [}] -> x}}
