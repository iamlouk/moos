-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IntegerNegateA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Integer -> Integer}}
