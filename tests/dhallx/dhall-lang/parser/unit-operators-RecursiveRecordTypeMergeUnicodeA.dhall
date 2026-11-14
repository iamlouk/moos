-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/RecursiveRecordTypeMergeUnicodeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{x ⩓ y}}
