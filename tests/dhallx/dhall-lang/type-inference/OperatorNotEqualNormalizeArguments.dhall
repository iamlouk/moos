-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorNotEqualNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{Bool}}
