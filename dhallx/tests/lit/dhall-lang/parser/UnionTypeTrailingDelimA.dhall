-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeTrailingDelimA.dhall | FileCheck %s

-- CHECK: {{<x : T \| y : U>}}
