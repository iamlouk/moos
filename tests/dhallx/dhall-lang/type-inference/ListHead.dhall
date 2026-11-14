-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListHeadA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall a : Type -> forall _ : List a -> Optional a}}
