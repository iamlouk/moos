-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorOrA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
