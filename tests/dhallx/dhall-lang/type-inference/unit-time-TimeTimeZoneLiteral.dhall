-- RUN: %dhall --check %lang/tests/type-inference/success/unit/time/TimeTimeZoneLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] time : Time, timeZone : TimeZone [}]}}
