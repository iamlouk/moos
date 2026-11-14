-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalFoldA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Natural -> forall natural : Type -> forall succ : \(forall _ : natural -> natural\) -> forall zero : natural -> natural}}
