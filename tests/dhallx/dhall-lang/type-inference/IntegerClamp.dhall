-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IntegerClampA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall _ : Integer -> Natural}}
