-- RUN: %dhall --parse %lang/tests/parser/success/time/DateTimeTimeZoneA.dhall | FileCheck %s

-- CHECK: {{2020-01-01T12:00:00-08:00}}
