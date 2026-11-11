-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordTypeMergeLhsEmptyA.dhall | FileCheck %s

-- CHECK: {{[{] a : Bool [}]}}
