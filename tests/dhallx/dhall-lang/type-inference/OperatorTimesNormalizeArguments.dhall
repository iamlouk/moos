-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorTimesNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
