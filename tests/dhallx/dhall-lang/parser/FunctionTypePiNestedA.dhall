-- RUN: %dhall --parse %lang/tests/parser/success/unit/FunctionTypePiNestedA.dhall | FileCheck %s

-- CHECK: {{forall x : T -> forall y : U -> V}}
