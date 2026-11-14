-- RUN: %dhall --parse %lang/tests/parser/success/unit/LetNestedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{let x = \(v : T\) in let y = \(w : U\) in e}}
