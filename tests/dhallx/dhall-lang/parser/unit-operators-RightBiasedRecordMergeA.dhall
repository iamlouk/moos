-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/RightBiasedRecordMergeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{x // y}}
