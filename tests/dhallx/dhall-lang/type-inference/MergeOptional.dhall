-- RUN: %dhall --check %lang/tests/type-inference/success/unit/MergeOptionalA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(x : Optional Bool\) -> Natural}}
