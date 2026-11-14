-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeXYTA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<x \| y : T>}}
