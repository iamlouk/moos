-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorOrA.dhall | FileCheck %s

-- CHECK: {{Bool}}
