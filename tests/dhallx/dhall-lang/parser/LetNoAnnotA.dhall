-- RUN: %dhall --parse %lang/tests/parser/success/unit/LetNoAnnotA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{let x = y in e}}
