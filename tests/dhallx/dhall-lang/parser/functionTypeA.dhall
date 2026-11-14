-- RUN: %dhall --parse %lang/tests/parser/success/functionTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Bool -> forall _ : Bool -> Bool}}
