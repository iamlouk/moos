-- XFAIL: *
-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NoneA.dhall | FileCheck %s

-- CHECK: {{forall a : Type -> Optional a}}
