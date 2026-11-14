-- RUN: %dhall --parse %lang/tests/parser/success/functionTypeA.dhall | FileCheck %s

-- CHECK: {{forall _ : Bool -> forall _ : Bool -> Bool}}
