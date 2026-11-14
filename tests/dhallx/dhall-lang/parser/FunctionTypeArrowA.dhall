-- RUN: %dhall --parse %lang/tests/parser/success/unit/FunctionTypeArrowA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : T -> U}}
