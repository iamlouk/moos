-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeXTYA.dhall | FileCheck %s

-- CHECK: {{<x : T \| y>}}
