-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionNamedArgA.dhall | FileCheck %s

-- CHECK: {{forall x : Bool -> Bool}}
