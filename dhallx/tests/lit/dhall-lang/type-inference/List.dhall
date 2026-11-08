-- XFAIL: *
-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListA.dhall | FileCheck %s

-- CHECK: {{forall a : Type -> Type}}
