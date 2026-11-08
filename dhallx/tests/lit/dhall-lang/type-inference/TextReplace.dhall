-- XFAIL: *
-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TextReplaceA.dhall | FileCheck %s

-- CHECK: {{forall _ : Text -> forall _ : Text -> forall _ : Text -> Text}}
