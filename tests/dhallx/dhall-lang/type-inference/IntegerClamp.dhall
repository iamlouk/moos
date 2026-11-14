-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IntegerClampA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Integer -> Natural}}
