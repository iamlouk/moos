-- RUN: %dhall --parse %lang/tests/parser/success/unit/FunctionTypePiUnicodeA.dhall | FileCheck %s

-- CHECK: {{forall x : T -> U}}
