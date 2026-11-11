-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IntegerClampA.dhall | FileCheck %s

-- CHECK: {{forall _ : Integer -> Natural}}
