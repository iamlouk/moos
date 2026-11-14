-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/emptyPath1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://example\.com/}}
