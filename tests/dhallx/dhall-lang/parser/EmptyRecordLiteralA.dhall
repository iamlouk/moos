-- RUN: %dhall --parse %lang/tests/parser/success/unit/EmptyRecordLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{]=[}]}}
