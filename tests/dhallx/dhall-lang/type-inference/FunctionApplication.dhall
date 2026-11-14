-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionApplicationA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
