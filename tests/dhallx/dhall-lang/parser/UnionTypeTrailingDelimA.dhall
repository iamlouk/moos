-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeTrailingDelimA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<x : T \| y : U>}}
