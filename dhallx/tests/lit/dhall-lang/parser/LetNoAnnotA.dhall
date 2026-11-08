-- RUN: %dhall --parse %lang/tests/parser/success/unit/LetNoAnnotA.dhall | FileCheck %s

-- CHECK: {{let x = y in e}}
