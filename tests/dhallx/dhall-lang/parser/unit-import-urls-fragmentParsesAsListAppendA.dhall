-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/fragmentParsesAsListAppendA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://example\.com/foo # bar}}
