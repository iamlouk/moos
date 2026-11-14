-- RUN: %dhall --parse %lang/tests/parser/success/unit/LetMultiA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{let x = \(v : T\) in let y = \(w : U\) in e}}
