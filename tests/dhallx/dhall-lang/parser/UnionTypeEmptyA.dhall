-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<>}}
