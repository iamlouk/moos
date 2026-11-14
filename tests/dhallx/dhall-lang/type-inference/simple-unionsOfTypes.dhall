-- RUN: %dhall --check %lang/tests/type-inference/success/simple/unionsOfTypesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<Left : Type -> Type \| Right : Type>}}
