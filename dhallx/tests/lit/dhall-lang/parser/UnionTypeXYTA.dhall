-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeXYTA.dhall | FileCheck %s

-- CHECK: {{<x \| y : T>}}
