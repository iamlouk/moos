-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/MergeWithTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\T : Type -> \\f : \(forall _ : T -> Bool\) -> \\x : T -> f x}}
