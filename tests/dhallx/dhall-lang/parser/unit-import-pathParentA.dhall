-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/pathParentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\.\./parent/path}}
