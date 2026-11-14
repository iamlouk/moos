-- RUN: %dhall --check %lang/tests/type-inference/success/simple/mergeEquivalenceA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(a : Type\) -> forall \(f : Natural -> a\) -> forall \(ts : <Bar : Natural \| Baz : Natural>\) -> a}}
