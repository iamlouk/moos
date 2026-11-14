-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorAndA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
