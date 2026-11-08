-- XFAIL: *
-- RUN: %dhall --check %lang/tests/type-inference/success/unit/UnionConstructorFieldA.dhall | FileCheck %s

-- CHECK: {{forall _ : Bool -> <x : Bool>}}
