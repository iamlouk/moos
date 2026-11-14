-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalBuildImplementationA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\f : \(forall \(natural : Type\) -> \(natural -> natural\) -> natural -> natural\) -> f Natural \(\\x : Natural -> x \+ 1\) 0}}
