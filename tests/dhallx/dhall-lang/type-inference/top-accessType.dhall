-- RUN: %dhall --check %lang/tests/type-inference/success/accessTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(record : [{] x : Type, y : Type -> Type [}]\) -> Type}}
