-- RUN: %dhall --parse %lang/tests/parser/success/unit/FunctionTypePiA.dhall | FileCheck %s

-- CHECK: {{forall x : T -> U}}
