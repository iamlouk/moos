-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ConstructorShiftA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(t : Type\) -> forall \(t : t\) -> <t : t@1>}}
