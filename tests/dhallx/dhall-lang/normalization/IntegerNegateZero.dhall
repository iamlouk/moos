-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerNegateZeroA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\+0}}
