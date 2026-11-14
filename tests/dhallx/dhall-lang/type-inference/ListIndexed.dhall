-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListIndexedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall a : Type -> forall _ : List a -> List [{] index : Natural, value : a [}]}}
