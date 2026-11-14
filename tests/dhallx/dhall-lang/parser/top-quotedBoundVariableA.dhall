-- RUN: %dhall --parse %lang/tests/parser/success/quotedBoundVariableA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\(\\Natural/even : \(Natural -> Bool\) -> Natural/even\) Natural/odd 0}}
