-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorEqualNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
