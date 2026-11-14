-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeLeadingDelimA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<x : T \| y : U>}}
