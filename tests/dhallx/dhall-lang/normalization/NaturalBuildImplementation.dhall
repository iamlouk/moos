-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalBuildImplementationA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\f : \(forall natural : Type -> forall _ : \(forall _ : natural -> natural\) -> forall _ : natural -> natural\) -> f Natural \(\\x : Natural -> x \+ 1\) 0}}
