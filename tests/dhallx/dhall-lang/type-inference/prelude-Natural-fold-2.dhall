-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Natural/fold/2A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(natural : Type\) -> forall \(succ : natural -> natural\) -> forall \(zero : natural\) -> natural}}
