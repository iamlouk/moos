-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/RecursiveRecordMergeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{x ∧ y}}
