-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorEqualNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{Bool}}
