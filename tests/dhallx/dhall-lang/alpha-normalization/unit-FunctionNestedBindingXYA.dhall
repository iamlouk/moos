-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionNestedBindingXYA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall x : Bool -> forall y : Bool -> Bool}}
