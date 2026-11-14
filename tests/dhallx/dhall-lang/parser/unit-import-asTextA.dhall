-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/asTextA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://example\.com/foo as Text}}
