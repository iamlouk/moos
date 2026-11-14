-- RUN: %dhall --check %lang/tests/type-inference/success/unit/SomeTrueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Optional Bool}}
