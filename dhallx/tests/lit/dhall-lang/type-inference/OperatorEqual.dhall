-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorEqualA.dhall | FileCheck %s

-- CHECK: {{Bool}}
