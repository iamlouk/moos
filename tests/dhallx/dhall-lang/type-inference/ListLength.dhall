-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListLengthA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall a : Type -> forall _ : List a -> Natural}}
