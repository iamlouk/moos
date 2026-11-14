-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListFoldOneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\T : Type -> \\f : \(T -> Bool -> Bool\) -> \\x : T -> f x True}}
