-- RUN: %dhall --parse %lang/tests/parser/success/quotedBoundVariableA.dhall | FileCheck %s

-- CHECK: {{\(\\Natural/even : forall _ : Natural -> Bool -> Natural/even\) Natural/odd 0}}
