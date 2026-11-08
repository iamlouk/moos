-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalToIntegerA.dhall | FileCheck %s

-- CHECK: {{forall _ : Natural -> Integer}}
