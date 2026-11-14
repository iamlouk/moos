-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalFoldA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural -> forall \(natural : Type\) -> forall \(succ : natural -> natural\) -> forall \(zero : natural\) -> natural}}
