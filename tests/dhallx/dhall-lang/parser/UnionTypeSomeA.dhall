-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeSomeA.dhall | FileCheck %s

-- CHECK: {{<Some : Natural>}}
