-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionNestedBindingXA.dhall | FileCheck %s

-- CHECK: {{forall x : Bool -> forall _ : Natural -> Bool}}
