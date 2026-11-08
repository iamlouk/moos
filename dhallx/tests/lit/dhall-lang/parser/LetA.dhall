-- RUN: %dhall --parse %lang/tests/parser/success/unit/LetA.dhall | FileCheck %s

-- CHECK: {{let x = \(v : T\) in e}}
