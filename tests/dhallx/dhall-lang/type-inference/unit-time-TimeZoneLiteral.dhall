-- RUN: %dhall --check %lang/tests/type-inference/success/unit/time/TimeZoneLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{TimeZone}}
