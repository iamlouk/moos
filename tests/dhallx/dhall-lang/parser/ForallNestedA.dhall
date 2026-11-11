-- RUN: %dhall --parse %lang/tests/parser/success/unit/ForallNestedA.dhall | FileCheck %s

-- CHECK: {{forall x : T -> forall y : U -> x}}
