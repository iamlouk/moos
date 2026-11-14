-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeEmptyDelimA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<>}}
