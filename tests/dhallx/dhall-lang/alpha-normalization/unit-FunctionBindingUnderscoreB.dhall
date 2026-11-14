-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionBindingUnderscoreB.dhall | FileCheck %s

-- CHECK: {{forall _ : Bool -> Bool}}
