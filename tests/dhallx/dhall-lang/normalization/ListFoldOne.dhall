-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListFoldOneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\T : Type -> \\f : \(forall _ : T -> forall _ : Bool -> Bool\) -> \\x : T -> f x True}}
