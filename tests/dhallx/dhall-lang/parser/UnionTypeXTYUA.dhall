-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeXTYUA.dhall | FileCheck %s

-- CHECK: {{<x : T \| y : U>}}
