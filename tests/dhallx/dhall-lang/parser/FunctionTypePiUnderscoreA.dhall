-- RUN: %dhall --parse %lang/tests/parser/success/unit/FunctionTypePiUnderscoreA.dhall | FileCheck %s

-- CHECK: {{forall _ : T -> U}}
