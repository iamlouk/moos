-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/pathHereA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\./relative/path}}
