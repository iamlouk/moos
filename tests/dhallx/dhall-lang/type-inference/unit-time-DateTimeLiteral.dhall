-- RUN: %dhall --check %lang/tests/type-inference/success/unit/time/DateTimeLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] date : Date, time : Time [}]}}
