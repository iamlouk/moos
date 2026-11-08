-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordLitPunA.dhall | FileCheck %s

-- CHECK: {{forall x : Bool -> [{] x : Bool [}]}}
