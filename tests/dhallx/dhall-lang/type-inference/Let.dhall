-- RUN: %dhall --check %lang/tests/type-inference/success/unit/LetA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
