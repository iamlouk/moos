-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalShowA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Natural -> Text}}
