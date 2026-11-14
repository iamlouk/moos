-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalBuildA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : \(forall natural : Type -> forall succ : \(forall _ : natural -> natural\) -> forall zero : natural -> natural\) -> Natural}}
