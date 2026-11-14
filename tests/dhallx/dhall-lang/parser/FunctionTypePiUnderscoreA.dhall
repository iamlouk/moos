-- RUN: %dhall --parse %lang/tests/parser/success/unit/FunctionTypePiUnderscoreA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : T -> U}}
