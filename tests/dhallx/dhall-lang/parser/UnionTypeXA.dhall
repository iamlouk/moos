-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeXA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<x>}}
