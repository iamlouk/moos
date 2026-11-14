-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorNotEqualNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
