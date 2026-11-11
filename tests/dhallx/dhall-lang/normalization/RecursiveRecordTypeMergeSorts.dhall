-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordTypeMergeSortsA.dhall | FileCheck %s

-- CHECK: {{[{] a : Kind, b : Kind [}]}}
