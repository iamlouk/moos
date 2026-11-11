-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionA.dhall | FileCheck %s

-- CHECK: {{forall _ : Bool -> Bool}}
