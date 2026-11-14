-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeXTYUA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<x : T \| y : U>}}
