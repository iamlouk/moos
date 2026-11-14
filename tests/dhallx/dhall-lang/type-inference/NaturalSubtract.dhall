-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalSubtractA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Natural -> forall _ : Natural -> Natural}}
