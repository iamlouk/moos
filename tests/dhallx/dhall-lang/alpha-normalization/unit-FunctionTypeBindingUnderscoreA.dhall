-- RUN: %dhall --alpha-normalize %lang/tests/alpha-normalization/success/unit/FunctionTypeBindingUnderscoreA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Bool -> Natural}}
