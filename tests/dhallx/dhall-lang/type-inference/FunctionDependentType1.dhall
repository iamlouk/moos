-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionDependentType1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(x : Bool\) -> Type}}
