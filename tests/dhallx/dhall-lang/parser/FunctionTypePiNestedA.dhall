-- RUN: %dhall --parse %lang/tests/parser/success/unit/FunctionTypePiNestedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(x : T\) -> forall \(y : U\) -> V}}
