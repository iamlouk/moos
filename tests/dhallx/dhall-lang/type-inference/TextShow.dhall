-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TextShowA.dhall | FileCheck %s

-- CHECK: {{forall _ : Text -> Text}}
