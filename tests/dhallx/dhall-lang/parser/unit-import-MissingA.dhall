-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/MissingA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{missing}}
