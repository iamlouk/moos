-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordLitPunSomeA.dhall | FileCheck %s

-- CHECK: {{[{] None : Natural, Some : forall _ : Bool -> Natural [}]}}
