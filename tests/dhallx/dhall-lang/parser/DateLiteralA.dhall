-- RUN: %dhall --parse %lang/tests/parser/success/unit/DateLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{2020-01-01}}
