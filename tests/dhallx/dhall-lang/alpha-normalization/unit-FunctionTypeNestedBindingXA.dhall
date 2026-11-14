-- RUN: %dhall --alpha-normalize %lang/tests/alpha-normalization/success/unit/FunctionTypeNestedBindingXA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Type -> forall _ : Type -> _@1}}
