-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeXYA.dhall | FileCheck %s

-- CHECK: {{<x \| y>}}
