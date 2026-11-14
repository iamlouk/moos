-- RUN: %dhall --parse %lang/tests/parser/success/time/TimeTimeZoneZA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] time = 00:00:00, timeZone = \+00:00 [}]}}
