-- RUN: %dhall --parse %lang/tests/parser/success/unit/TimeZoneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{TimeZone}}
