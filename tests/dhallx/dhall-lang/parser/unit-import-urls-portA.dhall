-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/portA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://example\.com:1234/foo}}
