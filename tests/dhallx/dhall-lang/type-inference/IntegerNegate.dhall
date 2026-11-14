-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IntegerNegateA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Integer -> Integer}}
