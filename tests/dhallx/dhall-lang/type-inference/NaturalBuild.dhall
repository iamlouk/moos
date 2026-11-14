-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalBuildA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\(forall \(natural : Type\) -> forall \(succ : natural -> natural\) -> forall \(zero : natural\) -> natural\) -> Natural}}
