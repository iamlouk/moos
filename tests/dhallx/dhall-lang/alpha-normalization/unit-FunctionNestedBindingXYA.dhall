-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionNestedBindingXYA.dhall | FileCheck %s

-- CHECK: {{forall x : Bool -> forall y : Bool -> Bool}}
