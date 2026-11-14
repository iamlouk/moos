-- RUN: %dhall --check %lang/tests/type-inference/success/unit/time/TimeZoneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
