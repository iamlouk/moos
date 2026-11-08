-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalEvenA.dhall | FileCheck %s

-- CHECK: {{forall _ : Natural -> Bool}}
