-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerNegateNegativeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\+7}}
