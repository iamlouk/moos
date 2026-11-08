-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListHeadA.dhall | FileCheck %s

-- CHECK: {{forall a : Type -> forall _ : List a -> Optional a}}
