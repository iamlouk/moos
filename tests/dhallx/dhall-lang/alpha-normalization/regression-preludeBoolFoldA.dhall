-- RUN: %dhall --alpha-normalize %lang/tests/alpha-normalization/success/regression/preludeBoolFoldA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\_ : Bool -> \\_ : Type -> \\_ : _ -> \\_ : _@1 -> if _@3 then _@1 else _}}
