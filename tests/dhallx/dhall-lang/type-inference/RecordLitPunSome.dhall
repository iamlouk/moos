-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordLitPunSomeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] None : Natural, Some : Bool -> Natural [}]}}
