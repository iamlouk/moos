-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorOrNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{Bool}}
