-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool -> Bool}}
