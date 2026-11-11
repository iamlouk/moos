-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IntegerToDoubleA.dhall | FileCheck %s

-- CHECK: {{forall _ : Integer -> Double}}
