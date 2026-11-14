-- RUN: %dhall --parse %lang/tests/parser/success/unit/LetA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{let x = \(v : T\) in e}}
