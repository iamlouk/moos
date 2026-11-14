-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/RecursiveRecordMergeUnicodeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{x ∧ y}}
