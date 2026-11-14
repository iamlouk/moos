-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/AsLocationAbsoluteA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{/absolute/import as Location}}
