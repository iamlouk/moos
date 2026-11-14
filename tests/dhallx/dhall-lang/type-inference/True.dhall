-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TrueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
