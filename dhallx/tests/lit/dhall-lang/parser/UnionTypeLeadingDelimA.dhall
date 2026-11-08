-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeLeadingDelimA.dhall | FileCheck %s

-- CHECK: {{<x : T \| y : U>}}
