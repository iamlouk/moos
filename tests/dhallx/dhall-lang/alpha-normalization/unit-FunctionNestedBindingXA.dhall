-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionNestedBindingXA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall x : Bool -> forall _ : Natural -> Bool}}
