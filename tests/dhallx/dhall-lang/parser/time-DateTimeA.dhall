-- RUN: %dhall --parse %lang/tests/parser/success/time/DateTimeA.dhall | FileCheck %s

-- CHECK: {{1960-12-25T04:23:34}}
