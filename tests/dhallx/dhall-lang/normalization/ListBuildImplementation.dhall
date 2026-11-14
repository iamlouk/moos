-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListBuildImplementationA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\T : Type -> \\f : \(forall list : Type -> forall _ : \(forall _ : T -> forall _ : list -> list\) -> forall _ : list -> list\) -> f \(List T\) \(\\a : T -> \\as : List T -> \[a\] # as\) \(\[\] : List T\)}}
