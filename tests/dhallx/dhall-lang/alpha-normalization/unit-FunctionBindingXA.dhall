-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionBindingXA.dhall | FileCheck %s

-- CHECK: {{forall x : Bool -> Bool}}
