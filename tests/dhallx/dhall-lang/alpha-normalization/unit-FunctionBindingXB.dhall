-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionBindingXB.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Bool -> Bool}}
