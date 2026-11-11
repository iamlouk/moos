-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IntegerShowA.dhall | FileCheck %s

-- CHECK: {{forall _ : Integer -> Text}}
