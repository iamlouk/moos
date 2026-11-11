-- RUN: %dhall --parse %lang/tests/parser/success/unit/LetAnnotA.dhall | FileCheck %s

-- CHECK: {{let x = \(y : T\) in e}}
