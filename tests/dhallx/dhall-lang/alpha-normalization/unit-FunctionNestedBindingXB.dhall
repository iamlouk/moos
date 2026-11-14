-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionNestedBindingXB.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Bool -> forall _ : Natural -> Bool}}
