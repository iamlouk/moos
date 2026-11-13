-- RUN: %dhall --parse %lang/tests/parser/success/unit/DateLiteralA.dhall | FileCheck %s

-- CHECK: {{2020-01-01}}
