-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorTimesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
