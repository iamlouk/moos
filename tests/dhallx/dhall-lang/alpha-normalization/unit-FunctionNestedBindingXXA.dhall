-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionNestedBindingXXA.dhall | FileCheck %s

-- CHECK: {{forall x : Bool -> forall x : Bool -> Bool}}
