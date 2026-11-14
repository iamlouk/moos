-- RUN: %dhall --alpha-normalize %lang/tests/alpha-normalization/success/unit/FunctionTypeNestedBindingXA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type -> Type -> _@1}}
