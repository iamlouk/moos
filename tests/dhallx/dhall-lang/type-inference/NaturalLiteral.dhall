-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
