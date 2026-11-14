-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListFoldEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\T : Type -> \\f : \(T -> Bool -> Bool\) -> True}}
