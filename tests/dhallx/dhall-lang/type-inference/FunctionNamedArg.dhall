-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionNamedArgA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(x : Bool\) -> Bool}}
