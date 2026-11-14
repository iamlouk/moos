-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FalseA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
