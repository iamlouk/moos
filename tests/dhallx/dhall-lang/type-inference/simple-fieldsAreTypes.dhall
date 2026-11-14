-- RUN: %dhall --check %lang/tests/type-inference/success/simple/fieldsAreTypesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Type, y : Type, z : Type -> Type [}]}}
