-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/emptyPathSegmentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://example\.com/foo//bar}}
