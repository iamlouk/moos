-- RUN: %dhall --parse %lang/tests/parser/success/whitespaceA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1}}
