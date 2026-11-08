-- RUN: %dhall --parse %lang/tests/parser/success/unit/LetMultiA.dhall | FileCheck %s

-- CHECK: {{let x = \(v : T\) in let y = \(w : U\) in e}}
