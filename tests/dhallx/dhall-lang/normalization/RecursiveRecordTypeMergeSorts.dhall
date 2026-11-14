-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecursiveRecordTypeMergeSortsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : Kind, b : Kind [}]}}
