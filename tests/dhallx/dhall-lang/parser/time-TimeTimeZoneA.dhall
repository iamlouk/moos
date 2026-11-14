-- RUN: %dhall --parse %lang/tests/parser/success/time/TimeTimeZoneA.dhall | FileCheck %s

-- CHECK: {{[{] time = 00:00:00, timeZone = \+00:00 [}]}}
