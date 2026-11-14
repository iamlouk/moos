-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListFoldEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\T : Type -> \\f : \(forall _ : T -> forall _ : Bool -> Bool\) -> True}}
