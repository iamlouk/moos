-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/pathTerminationListA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[\./example, \./example, \./example\]}}
