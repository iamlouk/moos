-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IntegerNegateA.dhall | FileCheck %s

-- CHECK: {{forall _ : Integer -> Integer}}
