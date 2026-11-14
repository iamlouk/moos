-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalIsZeroA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Natural -> Bool}}
