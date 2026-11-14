-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/pathAbsoluteA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{/absolute/path}}
