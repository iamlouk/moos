-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordLitPunCaptureA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(x : Bool\) -> forall \(x : Natural\) -> [{] x : Natural [}]}}
