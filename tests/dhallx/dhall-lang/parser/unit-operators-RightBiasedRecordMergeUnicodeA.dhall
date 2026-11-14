-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/RightBiasedRecordMergeUnicodeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{x // y}}
