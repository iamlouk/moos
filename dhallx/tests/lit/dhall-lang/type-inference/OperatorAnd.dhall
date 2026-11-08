-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorAndA.dhall | FileCheck %s

-- CHECK: {{Bool}}
