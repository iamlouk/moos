-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedRecordMergeLhsEmptyA.dhall | FileCheck %s

-- CHECK: {{\\x : [{] a : Bool [}] -> x}}
