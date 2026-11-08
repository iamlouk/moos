-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalShowA.dhall | FileCheck %s

-- CHECK: {{forall _ : Natural -> Text}}
