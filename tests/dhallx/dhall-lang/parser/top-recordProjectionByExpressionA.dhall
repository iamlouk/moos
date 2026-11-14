-- RUN: %dhall --parse %lang/tests/parser/success/recordProjectionByExpressionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{let example1 = \\A : Type -> \\B : Type -> \\C : [{] x : A, y : B [}] -> \(C\.\([{] x : A [}]\) : [{] x : A [}]\) in let example2 = \\A : Type -> \\B : Type -> \\C : [{] p : A, q : B [}] -> \(C\.\(let r = [{] p : A [}] in r\) : [{] p : A [}]\) in let A = Natural in let B = Text in \(example1 A B [{] x = 10, y = "Text" [}] ∧ example2 A B [{] p = 10, q = "Text" [}] : [{] x : A, p : A [}]\)}}
