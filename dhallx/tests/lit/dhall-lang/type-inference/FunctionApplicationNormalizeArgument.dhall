-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionApplicationNormalizeArgumentA.dhall | FileCheck %s

-- CHECK: {{forall _ : List Bool -> Natural}}
