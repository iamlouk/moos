-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionBindingXA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall x : Bool -> Bool}}
