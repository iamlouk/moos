-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionDependentType1A.dhall | FileCheck %s

-- CHECK: {{forall x : Bool -> Type}}
