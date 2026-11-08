-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionDependentType2A.dhall | FileCheck %s

-- CHECK: {{forall x : Bool -> Kind}}
