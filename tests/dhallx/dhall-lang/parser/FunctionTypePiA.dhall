-- RUN: %dhall --parse %lang/tests/parser/success/unit/FunctionTypePiA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(x : T\) -> U}}
