-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IntegerShowA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Integer -> Text}}
