-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordLitPunCaptureA.dhall | FileCheck %s

-- CHECK: {{forall x : Bool -> forall x : Natural -> [{] x : Natural [}]}}
