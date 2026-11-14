-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedRecordMergeLhsEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] a : Bool [}] -> x}}
