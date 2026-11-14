-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionApplicationNormalizeArgumentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : List Bool -> Natural}}
