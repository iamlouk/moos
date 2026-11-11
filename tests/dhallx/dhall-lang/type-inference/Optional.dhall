-- XFAIL: *
-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OptionalA.dhall | FileCheck %s

-- CHECK: {{forall _ : Type -> Type}}
