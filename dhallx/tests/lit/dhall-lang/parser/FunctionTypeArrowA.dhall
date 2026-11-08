-- RUN: %dhall --parse %lang/tests/parser/success/unit/FunctionTypeArrowA.dhall | FileCheck %s

-- CHECK: {{forall _ : T -> U}}
