-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalSubtractA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural -> Natural -> Natural}}
