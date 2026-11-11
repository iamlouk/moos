-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorAndNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{Bool}}
