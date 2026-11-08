-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorNotEqualA.dhall | FileCheck %s

-- CHECK: {{Bool}}
