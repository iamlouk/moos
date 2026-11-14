-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalOddA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Natural -> Bool}}
