-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalOddA.dhall | FileCheck %s

-- CHECK: {{forall _ : Natural -> Bool}}
