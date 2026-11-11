-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalIsZeroA.dhall | FileCheck %s

-- CHECK: {{forall _ : Natural -> Bool}}
