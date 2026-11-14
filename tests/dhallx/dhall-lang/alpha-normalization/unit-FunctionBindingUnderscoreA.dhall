-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionBindingUnderscoreA.dhall | FileCheck %s

-- CHECK: {{forall _ : Bool -> Bool}}
