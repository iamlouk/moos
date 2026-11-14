-- RUN: %dhall --parse %lang/tests/parser/success/time/TimeTimeZoneZA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{00:00:00 Z}}
