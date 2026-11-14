-- RUN: %dhall --parse %lang/tests/parser/success/unit/LetAnnotA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{let x = \(y : T\) in e}}
