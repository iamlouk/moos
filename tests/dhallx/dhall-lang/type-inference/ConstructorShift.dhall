-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ConstructorShiftA.dhall | FileCheck %s

-- CHECK: {{forall t : Type -> forall t : t -> <t : t@1>}}
