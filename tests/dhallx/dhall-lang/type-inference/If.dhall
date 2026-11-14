-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IfA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
