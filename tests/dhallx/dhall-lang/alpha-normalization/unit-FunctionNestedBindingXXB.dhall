-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionNestedBindingXXB.dhall | FileCheck %s

-- CHECK: {{forall _ : Bool -> forall _ : Bool -> Bool}}
