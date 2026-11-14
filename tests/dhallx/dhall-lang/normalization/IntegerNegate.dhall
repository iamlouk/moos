-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerNegateA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Integer/negate}}
