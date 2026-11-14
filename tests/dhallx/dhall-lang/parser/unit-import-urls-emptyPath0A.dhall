-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/emptyPath0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://example\.com}}
