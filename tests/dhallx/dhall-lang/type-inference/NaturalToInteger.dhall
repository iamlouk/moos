-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalToIntegerA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Natural -> Integer}}
