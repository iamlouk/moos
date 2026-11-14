-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\T : Type -> [{] a : Bool, b : T [}]}}
