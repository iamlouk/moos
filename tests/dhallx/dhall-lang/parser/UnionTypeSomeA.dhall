-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeSomeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<Some : Natural>}}
