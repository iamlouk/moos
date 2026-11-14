-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordTypeMergeLhsEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : Bool [}]}}
