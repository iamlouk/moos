-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorTimesNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{Natural}}
