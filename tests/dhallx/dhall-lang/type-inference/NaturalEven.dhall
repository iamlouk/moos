-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalEvenA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Natural -> Bool}}
