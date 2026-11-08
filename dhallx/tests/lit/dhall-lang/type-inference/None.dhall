-- XFAIL: *
-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NoneA.dhall | FileCheck %s

-- CHECK: {{forall A : Type -> Optional A}}
