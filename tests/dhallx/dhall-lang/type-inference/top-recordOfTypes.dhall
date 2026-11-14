-- RUN: %dhall --check %lang/tests/type-inference/success/recordOfTypesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Type, y : Type -> Type [}]}}
