-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/pathHomeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{~/home/anchored/path}}
