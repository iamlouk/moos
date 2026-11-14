-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorNotEqualA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
