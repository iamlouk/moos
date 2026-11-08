-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordTypeA.dhall | FileCheck %s

-- CHECK: {{\\T : Type -> [{] a : Bool, b : T [}]}}
