-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeXYA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<x \| y>}}
