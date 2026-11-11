-- RUN: %dhall --check %lang/tests/type-inference/success/unit/DoubleShowA.dhall | FileCheck %s

-- CHECK: {{forall _ : Double -> Text}}
