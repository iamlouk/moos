-- RUN: %dhall --parse %lang/tests/parser/success/time/TimeTimeZoneZA.dhall | FileCheck %s

-- CHECK: {{00:00:00 Z}}
