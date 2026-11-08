-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorTimesA.dhall | FileCheck %s

-- CHECK: {{Natural}}
