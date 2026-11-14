-- RUN: %dhall --parse %lang/tests/parser/success/unit/LetMultiA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{let x : T = v in let y : U = w in e}}
