-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionNestedBindingXYB.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Bool -> forall _ : Bool -> Bool}}
