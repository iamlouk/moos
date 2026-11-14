-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IntegerToDoubleA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Integer -> Double}}
