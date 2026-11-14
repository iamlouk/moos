-- RUN: %dhall --normalize %lang/tests/normalization/success/simple/naturalBuildA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] example0 = 1, example1 = 1, example2 = \\id : \(forall \(a : Type\) -> a -> a\) -> id Natural 1 [}]}}
