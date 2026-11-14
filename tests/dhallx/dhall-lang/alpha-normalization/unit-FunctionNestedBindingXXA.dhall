-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionNestedBindingXXA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall x : Bool -> forall x : Bool -> Bool}}
