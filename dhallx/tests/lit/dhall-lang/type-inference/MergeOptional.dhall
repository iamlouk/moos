-- RUN: %dhall --check %lang/tests/type-inference/success/unit/MergeOptionalA.dhall | FileCheck %s

-- CHECK: {{forall x : Optional Bool -> Natural}}
